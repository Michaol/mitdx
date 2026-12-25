use pyo3::prelude::*;

use crate::protocol::{get_datetime, get_volume};

use super::{
    decode_gbk, parse_f32_le, parse_u16_le, parse_u32_le, quote_price_divisor, quotes_packet_len,
    TdxClient, CMD_ID_BLOCK_DATA, CMD_ID_BLOCK_META, CMD_ID_F10_CATEGORY, CMD_ID_F10_CONTENT,
    CMD_ID_FINANCE, CMD_ID_QUOTES, CMD_ID_SECURITY_COUNT, CMD_ID_SECURITY_LIST, CMD_ID_XDXR,
};

#[pymethods]
impl TdxClient {
    pub fn get_report_file(
        &mut self,
        py: Python<'_>,
        filename: &str,
        offset: u32,
    ) -> PyResult<(u32, std::borrow::Cow<'_, [u8]>)> {
        // Build report file request packet
        let mut req = Vec::with_capacity(120);
        req.extend_from_slice(&[0x0C, 0x12, 0x34, 0x00, 0x00, 0x00]);
        let raw_data_len: u16 = 110;
        req.extend_from_slice(&raw_data_len.to_le_bytes());
        req.extend_from_slice(&raw_data_len.to_le_bytes());

        req.extend_from_slice(&0x06B9_u16.to_le_bytes()); // command: get report file
        req.extend_from_slice(&offset.to_le_bytes());
        req.extend_from_slice(&0x7530_u32.to_le_bytes()); // 30000 max chunk size

        // Filename: 100 bytes, zero-padded
        let mut fname_buf = [0u8; 100];
        let bytes = filename.as_bytes();
        let len = std::cmp::min(100, bytes.len());
        fname_buf[..len].copy_from_slice(&bytes[..len]);
        req.extend_from_slice(&fname_buf);

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 4 {
            return Ok((0, std::borrow::Cow::Borrowed(&[])));
        }

        let chunk_size = parse_u32_le(&data, 0, "chunk header")?;
        Ok((chunk_size, std::borrow::Cow::Owned(data[4..].to_vec())))
    }

    // ===============================================================
    //  get_xdxr_info  —  除权除息信息
    // ===============================================================
    pub fn get_xdxr_info(
        &mut self,
        py: Python<'_>,
        market: u8,
        code: &str,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let code_buf = Self::code_bytes(code);

        // Packet: 0c 1f 18 76 00 01 0b 00 0b 00 0f 00 01 00 <B6s>
        let mut req: Vec<u8> = vec![0x0c, 0x1f, 0x18, 0x76, 0x00, 0x01, 0x0b, 0x00, 0x0b, 0x00];
        req.extend_from_slice(&CMD_ID_XDXR.to_le_bytes());
        req.extend_from_slice(&1u16.to_le_bytes()); // count = 1
        req.push(market);
        req.extend_from_slice(&code_buf);

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 11 {
            return Ok(vec![]);
        }

        let mut pos: usize = 9; // skip 9 preamble bytes
        if pos + 2 > data.len() {
            return Ok(vec![]);
        }
        let num = parse_u16_le(&data, pos, "xdxr count")?;
        pos += 2;

        let mut results = Vec::with_capacity(num as usize);

        for _ in 0..num {
            // skip market(1) + code(6) = 7  +  1 reserved byte
            if pos + 8 > data.len() {
                break;
            }
            pos += 8;

            // datetime: category 9 means date-only
            let (year, month, day, _hour, _minute, new_pos) = match get_datetime(9, &data, pos) {
                Some(v) => v,
                None => break,
            };
            pos = new_pos;

            if pos >= data.len() {
                break;
            }
            let category = data[pos];
            pos += 1;

            // 16 bytes of category-specific floats / ints
            if pos + 16 > data.len() {
                break;
            }

            let dict = pyo3::types::PyDict::new(py);
            dict.set_item("year", year)?;
            dict.set_item("month", month)?;
            dict.set_item("day", day)?;
            dict.set_item("category", category)?;

            let cat_name = match category {
                1 => "除权除息",
                2 => "送配股上市",
                3 => "非流通股上市",
                4 => "未知股本变动",
                5 => "股本变化",
                6 => "增发新股",
                7 => "股份回购",
                8 => "增发新股上市",
                9 => "转配股上市",
                10 => "可转债上市",
                11 => "扩缩股",
                12 => "非流通股缩股",
                13 => "送认购权证",
                14 => "送认沽权证",
                _ => "未知",
            };
            dict.set_item("name", cat_name)?;

            if category == 1 {
                // fenhong, peigujia, songzhuangu, peigu  (4 x f32)
                dict.set_item("fenhong", parse_f32_le(&data, pos, "xdxr fenhong")?)?;
                dict.set_item("peigujia", parse_f32_le(&data, pos + 4, "xdxr peigujia")?)?;
                dict.set_item(
                    "songzhuangu",
                    parse_f32_le(&data, pos + 8, "xdxr songzhuangu")?,
                )?;
                dict.set_item("peigu", parse_f32_le(&data, pos + 12, "xdxr peigu")?)?;
            } else if category == 11 || category == 12 {
                // _, _, suogu, _  (u32, u32, f32, u32)
                dict.set_item("suogu", parse_f32_le(&data, pos + 8, "xdxr suogu")?)?;
            } else if category == 13 || category == 14 {
                // xingquanjia, _, fenshu, _  (f32, u32, f32, u32)
                dict.set_item("xingquanjia", parse_f32_le(&data, pos, "xdxr xingquanjia")?)?;
                dict.set_item("fenshu", parse_f32_le(&data, pos + 8, "xdxr fenshu")?)?;
            } else {
                // panqianliutong, qianzongguben, panhouliutong, houzongguben (4 x u32 -> get_volume)
                let raw0 = parse_u32_le(&data, pos, "xdxr panqianliutong")?;
                let raw1 = parse_u32_le(&data, pos + 4, "xdxr qianzongguben")?;
                let raw2 = parse_u32_le(&data, pos + 8, "xdxr panhouliutong")?;
                let raw3 = parse_u32_le(&data, pos + 12, "xdxr houzongguben")?;
                let v = |r: u32| if r == 0 { 0.0 } else { get_volume(r) };
                dict.set_item("panqianliutong", v(raw0))?;
                dict.set_item("qianzongguben", v(raw1))?;
                dict.set_item("panhouliutong", v(raw2))?;
                dict.set_item("houzongguben", v(raw3))?;
            }
            pos += 16;

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }

    // ===============================================================
    //  get_security_quotes  —  实时行情快照 (五档盘口)
    // ===============================================================
    pub fn get_security_quotes(
        &mut self,
        py: Python<'_>,
        stock_list: Vec<(u8, String)>,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let stock_len = stock_list.len();
        if stock_len == 0 {
            return Ok(vec![]);
        }
        let _ = self.require_stream()?;

        // F6-rust: compute in usize and reject (PyValueError) instead of silently
        // truncating the u16 wire fields. G1 batches at 80 stocks in Python.
        let pkg_data_len = quotes_packet_len(stock_len)?;

        let mut req = Vec::with_capacity(20 + stock_len * 7);
        req.extend_from_slice(&0x10c_u16.to_le_bytes());
        req.extend_from_slice(&0x02006320_u32.to_le_bytes());
        req.extend_from_slice(&pkg_data_len.to_le_bytes());
        req.extend_from_slice(&pkg_data_len.to_le_bytes());
        req.extend_from_slice(&CMD_ID_QUOTES.to_le_bytes());
        req.extend_from_slice(&0u32.to_le_bytes());
        req.extend_from_slice(&0u16.to_le_bytes());
        // Safe cast: quotes_packet_len guarantees stock_len <= 9360 < u16::MAX.
        req.extend_from_slice(&(stock_len as u16).to_le_bytes());

        for (market, code) in &stock_list {
            req.push(*market);
            let cb = Self::code_bytes(code);
            req.extend_from_slice(&cb);
        }

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 4 {
            return Ok(vec![]);
        }

        // skip 2 bytes (b1 cb), then read count
        let mut pos: usize = 2;
        let num_stock = parse_u16_le(&data, pos, "quotes count")?;
        pos += 2;

        let mut results = Vec::with_capacity(num_stock as usize);

        'record: for _ in 0..num_stock {
            if pos + 9 > data.len() {
                break;
            }
            let market = data[pos];
            let code_raw = &data[pos + 1..pos + 7];
            let code_str = std::str::from_utf8(code_raw)
                .unwrap_or("")
                .trim_end_matches('\0');
            // active1 = u16 at pos+7..pos+9, skip
            pos += 9;

            let (price, p1) = read_price!('record, &data, pos);
            pos = p1;
            let (last_close_diff, p2) = read_price!('record, &data, pos);
            pos = p2;
            let (open_diff, p3) = read_price!('record, &data, pos);
            pos = p3;
            let (high_diff, p4) = read_price!('record, &data, pos);
            pos = p4;
            let (low_diff, p5) = read_price!('record, &data, pos);
            pos = p5;

            // server time (get_price), reversed_bytes1 (get_price)
            let (server_time_raw, p6) = read_price!('record, &data, pos);
            pos = p6;
            let (_rb1, p7) = read_price!('record, &data, pos);
            pos = p7;

            // vol, cur_vol
            let (vol, p8) = read_price!('record, &data, pos);
            pos = p8;
            let (cur_vol, p9) = read_price!('record, &data, pos);
            pos = p9;

            // amount (u32 -> get_volume)
            if pos + 4 > data.len() {
                break;
            }
            let amount_raw = parse_u32_le(&data, pos, "quotes amount")?;
            let amount = get_volume(amount_raw);
            pos += 4;

            // s_vol, b_vol, rb2, rb3
            let (s_vol, pa) = read_price!('record, &data, pos);
            pos = pa;
            let (b_vol, pb) = read_price!('record, &data, pos);
            pos = pb;
            let (_rb2, pc) = read_price!('record, &data, pos);
            pos = pc;
            let (_rb3, pd) = read_price!('record, &data, pos);
            pos = pd;

            let price_divisor = quote_price_divisor(market, code_str);
            let cal =
                |base: i64, diff: i64| -> f64 { base.wrapping_add(diff) as f64 / price_divisor };

            let dict = pyo3::types::PyDict::new(py);
            dict.set_item("market", market)?;
            dict.set_item("code", code_str)?;
            dict.set_item("price", cal(price, 0))?;
            dict.set_item("last_close", cal(price, last_close_diff))?;
            dict.set_item("open", cal(price, open_diff))?;
            dict.set_item("high", cal(price, high_diff))?;
            dict.set_item("low", cal(price, low_diff))?;
            dict.set_item("servertime", server_time_raw)?;
            dict.set_item("vol", vol)?;
            dict.set_item("cur_vol", cur_vol)?;
            dict.set_item("amount", amount)?;
            dict.set_item("s_vol", s_vol)?;
            dict.set_item("b_vol", b_vol)?;

            // 5-level bid/ask
            for level in 1..=5u8 {
                let (bid, pe) = read_price!('record, &data, pos);
                pos = pe;
                let (ask, pf) = read_price!('record, &data, pos);
                pos = pf;
                let (bid_vol, pg) = read_price!('record, &data, pos);
                pos = pg;
                let (ask_vol, ph) = read_price!('record, &data, pos);
                pos = ph;

                dict.set_item(format!("bid{}", level), cal(price, bid))?;
                dict.set_item(format!("ask{}", level), cal(price, ask))?;
                dict.set_item(format!("bid_vol{}", level), bid_vol)?;
                dict.set_item(format!("ask_vol{}", level), ask_vol)?;
            }

            // trailing bytes: u16 + 4*get_price + (i16 + u16)
            if pos + 2 > data.len() {
                break;
            }
            pos += 2;
            for _ in 0..4 {
                let (_, pn) = read_price!('record, &data, pos);
                pos = pn;
            }
            if pos + 4 > data.len() {
                break;
            }
            pos += 4;

            // F9: never emit a record whose decode ran past the buffer end.
            if pos > data.len() {
                break;
            }

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }

    // ===============================================================
    //  get_company_info_category  —  F10 公司资料目录
    // ===============================================================
    pub fn get_company_info_category(
        &mut self,
        py: Python<'_>,
        market: u8,
        code: &str,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let code_buf = Self::code_bytes(code);

        // Packet: 0c 0f 10 9b 00 01 0e 00 0e 00 cf 02 <H6sI>
        let mut req: Vec<u8> = vec![0x0c, 0x0f, 0x10, 0x9b, 0x00, 0x01, 0x0e, 0x00, 0x0e, 0x00];
        req.extend_from_slice(&CMD_ID_F10_CATEGORY.to_le_bytes());
        req.extend_from_slice(&(market as u16).to_le_bytes());
        req.extend_from_slice(&code_buf);
        req.extend_from_slice(&0u32.to_le_bytes());

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 2 {
            return Ok(vec![]);
        }

        let num = parse_u16_le(&data, 0, "F10 category count")?;
        let mut pos: usize = 2;
        let mut results = Vec::with_capacity(num as usize);

        for _ in 0..num {
            if pos + 152 > data.len() {
                break;
            }
            // name: 64 bytes (GBK), filename: 80 bytes (ASCII), start: u32, length: u32
            let name_raw = &data[pos..pos + 64];
            let filename_raw = &data[pos + 64..pos + 144];
            let start_offset = parse_u32_le(&data, pos + 144, "F10 start offset")?;
            let length = parse_u32_le(&data, pos + 148, "F10 length")?;
            pos += 152;

            // Decode GBK name (trim nulls)
            let null_pos_n = name_raw.iter().position(|&b| b == 0).unwrap_or(64);
            let name = decode_gbk(&name_raw[..null_pos_n]);

            let null_pos_f = filename_raw.iter().position(|&b| b == 0).unwrap_or(80);
            let filename = String::from_utf8_lossy(&filename_raw[..null_pos_f]).to_string();

            let dict = pyo3::types::PyDict::new(py);
            dict.set_item("name", name)?;
            dict.set_item("filename", filename)?;
            dict.set_item("start", start_offset)?;
            dict.set_item("length", length)?;

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }

    // ===============================================================
    //  get_company_info_content  —  F10 公司资料内容
    // ===============================================================
    pub fn get_company_info_content(
        &mut self,
        py: Python<'_>,
        market: u8,
        code: &str,
        filename: &str,
        start: u32,
        length: u32,
    ) -> PyResult<String> {
        // Live TDX servers cap a single 0x02d0 response at 30,720 bytes (0x7800).
        // Fetch in 20,000-byte chunks and decode GBK once after assembly so
        // multi-byte characters spanning a chunk boundary are never split.
        const F10_CHUNK_SIZE: u32 = 20_000;
        const MAX_F10_ROUNDS: usize = 256;

        if length == 0 {
            return Ok(String::new());
        }

        let code_buf = Self::code_bytes(code);

        // filename: 80 bytes zero-padded
        let mut fname_buf = [0u8; 80];
        let fb = filename.as_bytes();
        let flen = std::cmp::min(80, fb.len());
        fname_buf[..flen].copy_from_slice(&fb[..flen]);

        let mut raw_bytes = Vec::with_capacity(std::cmp::min(length as usize, 64 * 1024));
        let mut offset = start;
        let mut remaining = length;

        for _ in 0..MAX_F10_ROUNDS {
            if remaining == 0 {
                break;
            }
            let req_len = std::cmp::min(remaining, F10_CHUNK_SIZE);

            // Packet: 0c 07 10 9c 00 01 68 00 68 00 d0 02 <H6sH80sIII>
            let mut req: Vec<u8> =
                vec![0x0c, 0x07, 0x10, 0x9c, 0x00, 0x01, 0x68, 0x00, 0x68, 0x00];
            req.extend_from_slice(&CMD_ID_F10_CONTENT.to_le_bytes());
            req.extend_from_slice(&(market as u16).to_le_bytes());
            req.extend_from_slice(&code_buf);
            req.extend_from_slice(&0u16.to_le_bytes()); // padding
            req.extend_from_slice(&fname_buf);
            req.extend_from_slice(&offset.to_le_bytes());
            req.extend_from_slice(&req_len.to_le_bytes());
            req.extend_from_slice(&0u32.to_le_bytes()); // reserved

            let data = self.send_and_recv(py, &req)?;

            if data.len() < 12 {
                break;
            }

            // skip 10 bytes, then read content_length u16
            let content_length = parse_u16_le(&data, 10, "F10 content header")? as usize;
            let pos = 12;
            let take = std::cmp::min(content_length, data.len() - pos);
            if take == 0 {
                break;
            }

            raw_bytes.extend_from_slice(&data[pos..pos + take]);
            let taken = take as u32;
            offset = offset.saturating_add(taken);
            remaining = remaining.saturating_sub(taken);

            if taken < req_len {
                break;
            }
        }

        Ok(decode_gbk(&raw_bytes))
    }

    // ===============================================================
    //  get_finance_info  —  财务信息摘要
    // ===============================================================
    pub fn get_finance_info(
        &mut self,
        py: Python<'_>,
        market: u8,
        code: &str,
    ) -> PyResult<Py<PyAny>> {
        let code_buf = Self::code_bytes(code);

        // Packet: 0c 1f 18 76 00 01 0b 00 0b 00 10 00 01 00 <B6s>
        let mut req: Vec<u8> = vec![0x0c, 0x1f, 0x18, 0x76, 0x00, 0x01, 0x0b, 0x00, 0x0b, 0x00];
        req.extend_from_slice(&CMD_ID_FINANCE.to_le_bytes());
        req.extend_from_slice(&1u16.to_le_bytes()); // count = 1
        req.push(market);
        req.extend_from_slice(&code_buf);

        let data = self.send_and_recv(py, &req)?;

        // Response: 2 bytes count + 7 bytes (market+code) + 136 bytes struct.
        // struct (pytdx get_finance_info.py): "<fHHIIffffffffffffffffffffffffffffff"
        //   1f + 2H + 2I + 30f = 35 values = 4 + 2 + 2 + 4 + 4 + 120 = 136 bytes.
        // The last two floats are baoliu1 (exposed as meigujingzichan) and baoliu2;
        // pytdx returns both unscaled. (F14)
        let header_len = 2 + 7; // count(2) + market(1) + code(6)
        if data.len() < header_len + 136 {
            let dict = pyo3::types::PyDict::new(py);
            return Ok(dict.into_any().unbind());
        }

        let b = &data[header_len..];

        let dict = pyo3::types::PyDict::new(py);
        dict.set_item("market", market)?;
        dict.set_item("code", code)?;

        // f32 liutongguben (offset 0)
        dict.set_item("liutongguben", parse_f32_le(b, 0, "liutongguben")? as f64 * 10000.0)?;
        // u16 province (offset 4)
        dict.set_item("province", parse_u16_le(b, 4, "province")? as u32)?;
        // u16 industry (offset 6)
        dict.set_item("industry", parse_u16_le(b, 6, "industry")? as u32)?;
        // u32 updated_date (offset 8)
        dict.set_item("updated_date", parse_u32_le(b, 8, "updated_date")?)?;
        // u32 ipo_date (offset 12)
        dict.set_item("ipo_date", parse_u32_le(b, 12, "ipo_date")?)?;
        // 29 x f32 starting at offset 16
        let fields = [
            "zongguben",
            "guojiagu",
            "faqirenfarengu",
            "farengu",
            "bgu",
            "hgu",
            "zhigonggu",
            "zongzichan",
            "liudongzichan",
            "gudingzichan",
            "wuxingzichan",
            "gudongrenshu",
            "liudongfuzhai",
            "changqifuzhai",
            "zibengongjijin",
            "jingzichan",
            "zhuyingshouru",
            "zhuyinglirun",
            "yingshouzhangkuan",
            "yingyelirun",
            "touzishouyu",
            "jingyingxianjinliu",
            "zongxianjinliu",
            "cunhuo",
            "lirunzonghe",
            "shuihoulirun",
            "jinglirun",
            "weifenpeilirun",
            "meigujingzichan",
        ];
        for (idx, name) in fields.iter().enumerate() {
            let off = 16 + idx * 4;
            let val = parse_f32_le(b, off, name)? as f64;
            // Unit scaling (intentional fix over legacy pytdx's 10x monetary bug):
            // - share-count fields (万股 -> 股): * 10000.0
            //   (note: guojiagu/faqirenfarengu/farengu/zhigonggu are repurposed on live servers)
            // - unscaled fields (gudongrenshu, meigujingzichan = baoliu1): raw
            // - monetary fields (千元 -> 元): * 1000.0
            let scaled = match *name {
                "gudongrenshu" | "meigujingzichan" => val,
                "zongguben" | "guojiagu" | "faqirenfarengu" | "farengu" | "bgu" | "hgu"
                | "zhigonggu" => val * 10000.0,
                _ => val * 1000.0,
            };
            dict.set_item(*name, scaled)?;
        }
        // baoliu2 (offset 132, last of the 30 floats): pytdx returns it raw. (F14)
        dict.set_item("baoliu2", parse_f32_le(b, 132, "baoliu2")? as f64)?;

        Ok(dict.into_any().unbind())
    }

    /// Get the total number of securities for a given market.
    /// market: 0 = Shenzhen (深圳), 1 = Shanghai (上海)
    /// Returns the total count of securities.
    pub fn get_security_count(&mut self, py: Python<'_>, market: u8) -> PyResult<u16> {
        // Build request: 0c 0c 18 6c 00 01 08 00 08 00 4e 04 <market_u16> 75 c7 33 01
        let mut req = Vec::with_capacity(18);
        req.extend_from_slice(&[0x0c, 0x0c, 0x18, 0x6c, 0x00, 0x01, 0x08, 0x00, 0x08, 0x00]);
        req.extend_from_slice(&CMD_ID_SECURITY_COUNT.to_le_bytes()); // 4e 04
        req.extend_from_slice(&(market as u16).to_le_bytes());
        req.extend_from_slice(&[0x75, 0xc7, 0x33, 0x01]);

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 2 {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "Malformed security count response: expected at least 2 bytes",
            ));
        }

        parse_u16_le(&data, 0, "count")
    }

    /// Get a batch of securities for a given market, starting from `start`.
    /// market: 0 = Shenzhen (深圳), 1 = Shanghai (上海)
    /// start: offset (typically 0, 1000, 2000, ...)
    /// Returns a list of dicts with keys: code, name, volunit, decimal_point, pre_close.
    pub fn get_security_list(
        &mut self,
        py: Python<'_>,
        market: u8,
        start: u16,
    ) -> PyResult<Vec<Py<PyAny>>> {
        // Build request: 0c 01 18 64 01 01 06 00 06 00 50 04 <market_u16> <start_u16>
        let mut req = Vec::with_capacity(16);
        req.extend_from_slice(&[0x0c, 0x01, 0x18, 0x64, 0x01, 0x01, 0x06, 0x00, 0x06, 0x00]);
        req.extend_from_slice(&CMD_ID_SECURITY_LIST.to_le_bytes()); // 50 04
        req.extend_from_slice(&(market as u16).to_le_bytes());
        req.extend_from_slice(&start.to_le_bytes());

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 2 {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "Malformed security list response: expected at least 2 bytes",
            ));
        }

        let num = parse_u16_le(&data, 0, "list header")? as usize;

        let mut pos = 2;
        let mut results = Vec::with_capacity(num);

        for _ in 0..num {
            // Each record is 29 bytes:
            //   6s  code (ASCII)          offset 0..6
            //   H   volunit               offset 6..8
            //   8s  name (GBK encoded)    offset 8..16
            //   4s  reserved1 (ignored)   offset 16..20
            //   B   decimal_point         offset 20
            //   I   pre_close_raw         offset 21..25
            //   4s  reserved2 (ignored)   offset 25..29
            if pos + 29 > data.len() {
                break;
            }

            let record = &data[pos..pos + 29];
            pos += 29;

            // code: 6 bytes ASCII, strip null bytes
            let code_bytes = &record[0..6];
            let code = String::from_utf8_lossy(code_bytes)
                .trim_end_matches('\0')
                .to_string();

            // volunit: u16 LE at offset 6
            let volunit = parse_u16_le(record, 6, "volunit")?;

            // name: 8 bytes GBK at offset 8, strip null bytes
            let name_bytes = &record[8..16];
            let name = decode_gbk(name_bytes).trim_end_matches('\0').to_string();

            // decimal_point: u8 at offset 20
            let decimal_point = record[20];

            // pre_close: IEEE-754 little-endian f32 at offset 21 (not TDX get_volume()).
            let pre_close = parse_f32_le(record, 21, "pre_close")? as f64;

            let dict = pyo3::types::PyDict::new(py);
            dict.set_item("code", code)?;
            dict.set_item("volunit", volunit)?;
            dict.set_item("name", name)?;
            dict.set_item("decimal_point", decimal_point)?;
            dict.set_item("pre_close", pre_close)?;

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }

    // ===============================================================
    //  get_block_info_meta  —  板块元数据
    // ===============================================================
    /// Get block file metadata (size, hash).
    /// block_file: e.g. "block_zs.dat", "block_gn.dat", "block_fg.dat"
    pub fn get_block_info_meta(
        &mut self,
        py: Python<'_>,
        block_file: &str,
    ) -> PyResult<Py<PyAny>> {
        // Packet: 0C 39 18 69 00 01 2A 00 2A 00 C5 02 <40s>
        let mut req = Vec::with_capacity(54);
        req.extend_from_slice(&[0x0C, 0x39, 0x18, 0x69, 0x00, 0x01, 0x2A, 0x00, 0x2A, 0x00]);
        req.extend_from_slice(&CMD_ID_BLOCK_META.to_le_bytes());
        let file_bytes = block_file.as_bytes();
        let mut buf = [0u8; 40]; // 0x2a - 2 = 40
        let len = std::cmp::min(40, file_bytes.len());
        buf[..len].copy_from_slice(&file_bytes[..len]);
        req.extend_from_slice(&buf);

        let data = self.send_and_recv(py, &req)?;

        // Response: I(4) size + 1s + 32s hash + 1s = 38 bytes
        if data.len() < 38 {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "Malformed block meta response",
            ));
        }

        let size = parse_u32_le(&data, 0, "block size")?;
        let hash_bytes = &data[5..37];
        let hash_value = String::from_utf8_lossy(hash_bytes)
            .trim_end_matches('\0')
            .to_string();

        let dict = pyo3::types::PyDict::new(py);
        dict.set_item("size", size)?;
        dict.set_item("hash_value", hash_value)?;

        Ok(dict.into_any().unbind())
    }

    // ===============================================================
    //  get_block_info  —  板块详情数据
    // ===============================================================
    /// Get block file data chunk.
    /// block_file: e.g. "block_zs.dat"
    /// start: byte offset
    /// size: chunk size to request (typically <= 0x7530)
    /// Returns raw bytes (skip first 4 bytes of response body).
    pub fn get_block_info(
        &mut self,
        py: Python<'_>,
        block_file: &str,
        start: u32,
        size: u32,
    ) -> PyResult<std::borrow::Cow<'_, [u8]>> {
        // Packet: 0c 37 18 6a 00 01 6e 00 6e 00 b9 06 <I I 100s>
        let mut req = Vec::with_capacity(120);
        req.extend_from_slice(&[0x0c, 0x37, 0x18, 0x6a, 0x00, 0x01, 0x6e, 0x00, 0x6e, 0x00]);
        req.extend_from_slice(&CMD_ID_BLOCK_DATA.to_le_bytes());
        req.extend_from_slice(&start.to_le_bytes());
        req.extend_from_slice(&size.to_le_bytes());
        // pytdx: struct.pack("<II{0x6e-10}s", start, size, block_file)
        // 0x6e = 110 bytes total payload. cmd(2) + start(4) + size(4) + file_buf(100) = 110
        let file_bytes = block_file.as_bytes();
        let mut file_buf = [0u8; 100];
        let len = std::cmp::min(100, file_bytes.len());
        file_buf[..len].copy_from_slice(&file_bytes[..len]);
        req.extend_from_slice(&file_buf);

        let data = self.send_and_recv(py, &req)?;

        // Response: skip first 4 bytes, return the rest
        if data.len() <= 4 {
            return Ok(std::borrow::Cow::Borrowed(&[]));
        }

        Ok(std::borrow::Cow::Owned(data[4..].to_vec()))
    }
}
