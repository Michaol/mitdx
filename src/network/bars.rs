use pyo3::prelude::*;

use crate::protocol::{get_datetime, get_price, get_price_checked, get_time, get_volume};

use super::{
    parse_u16_le, parse_u32_le, quote_price_divisor, tick_price_divisor, TdxClient, CMD_ID_BARS,
    CMD_ID_HISTORY_MINUTE_TIME, CMD_ID_HISTORY_TRANSACTION, CMD_ID_MINUTE_TIME, CMD_ID_TRANSACTION,
};

#[pymethods]
impl TdxClient {
    /// category: 0..11, market: 0/1, code: "600036", start: offset, count: num
    pub fn get_security_bars(
        &mut self,
        py: Python<'_>,
        category: u16,
        market: u8,
        code: &str,
        start: u16,
        count: u16,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let req = Self::build_bars_request(category, market, code, start, count);

        // F13: blocking socket I/O runs with the GIL released; the request was
        // built above and the response is parsed into Python objects below.
        let data = self.send_and_recv(py, &req)?;

        if data.len() < 2 {
            return Ok(vec![]);
        }

        let ret_count = parse_u16_le(&data, 0, "bar")?;
        let mut pos = 2;
        let mut pre_diff_base: i64 = 0;

        let mut results = Vec::with_capacity(ret_count as usize);

        for _ in 0..ret_count {
            let (year, month, day, hour, minute, new_pos) = match get_datetime(category, &data, pos)
            {
                Some(v) => v,
                None => break,
            };
            pos = new_pos;

            let (price_open_diff, price_close_diff, price_high_diff, price_low_diff, new_pos) =
                Self::read_bar_diffs(&data, pos);
            pos = new_pos;

            // Boundary check: need 8 more bytes (vol u32 + amount u32)
            if pos + 8 > data.len() {
                break;
            }

            let vol_raw = parse_u32_le(&data, pos, "volume")?;
            let vol = get_volume(vol_raw);
            pos += 4;

            let db_vol_raw = parse_u32_le(&data, pos, "amount")?;
            let amount = get_volume(db_vol_raw);
            pos += 4;

            let (open, high, low, close, new_base) = Self::bar_prices(
                price_open_diff,
                price_close_diff,
                price_high_diff,
                price_low_diff,
                pre_diff_base,
            );
            pre_diff_base = new_base;

            let dt_str = format!("{}-{:02}-{:02} {:02}:{:02}", year, month, day, hour, minute);
            let dict = Self::bar_dict(py, &dt_str, (open, high, low, close), vol, amount)?;

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }

    // ===============================================================
    //  get_index_bars  —  指数K线 (含涨跌家数)
    // ===============================================================
    /// Get index K-line bars. Same protocol as security bars (0x052D) but response
    /// includes up_count/down_count fields (number of advancing/declining stocks).
    pub fn get_index_bars(
        &mut self,
        py: Python<'_>,
        category: u16,
        market: u8,
        code: &str,
        start: u16,
        count: u16,
    ) -> PyResult<Vec<Py<PyAny>>> {
        // Same packet structure as get_security_bars
        let req = Self::build_bars_request(category, market, code, start, count);

        // F13: blocking socket I/O runs with the GIL released; the request was
        // built above and the response is parsed into Python objects below.
        let data = self.send_and_recv(py, &req)?;

        if data.len() < 2 {
            return Ok(vec![]);
        }

        let ret_count = parse_u16_le(&data, 0, "index bar count")?;
        let mut pos = 2;
        let mut pre_diff_base: i64 = 0;

        let mut results = Vec::with_capacity(ret_count as usize);

        for _ in 0..ret_count {
            let (year, month, day, hour, minute, new_pos) = match get_datetime(category, &data, pos)
            {
                Some(v) => v,
                None => break,
            };
            pos = new_pos;

            let (price_open_diff, price_close_diff, price_high_diff, price_low_diff, new_pos) =
                Self::read_bar_diffs(&data, pos);
            pos = new_pos;

            // Need 12 more bytes: vol(4) + amount(4) + up_count(2) + down_count(2)
            if pos + 12 > data.len() {
                break;
            }

            let vol_raw = parse_u32_le(&data, pos, "volume")?;
            let vol = get_volume(vol_raw);
            pos += 4;

            let db_vol_raw = parse_u32_le(&data, pos, "amount")?;
            let amount = get_volume(db_vol_raw);
            pos += 4;

            // Index-specific: up_count and down_count
            let up_count = parse_u16_le(&data, pos, "up_count")?;
            pos += 2;
            let down_count = parse_u16_le(&data, pos, "down_count")?;
            pos += 2;

            let (open, high, low, close, new_base) = Self::bar_prices(
                price_open_diff,
                price_close_diff,
                price_high_diff,
                price_low_diff,
                pre_diff_base,
            );
            pre_diff_base = new_base;

            let dt_str = format!("{}-{:02}-{:02} {:02}:{:02}", year, month, day, hour, minute);
            let dict = Self::bar_dict(py, &dt_str, (open, high, low, close), vol, amount)?;
            dict.set_item("up_count", up_count)?;
            dict.set_item("down_count", down_count)?;

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }

    // ===============================================================
    //  get_minute_time_data  —  当日分时数据
    // ===============================================================
    /// Get intraday minute-by-minute price/volume data for today.
    /// Returns list of dicts with keys: price, vol.
    pub fn get_minute_time_data(
        &mut self,
        py: Python<'_>,
        market: u8,
        code: &str,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let code_buf = Self::code_bytes(code);

        // Packet: 0c 1b 08 00 01 01 0e 00 0e 00 1d 05 <H6sI>
        let mut req = Vec::with_capacity(24);
        req.extend_from_slice(&[0x0c, 0x1b, 0x08, 0x00, 0x01, 0x01, 0x0e, 0x00, 0x0e, 0x00]);
        req.extend_from_slice(&CMD_ID_MINUTE_TIME.to_le_bytes());
        req.extend_from_slice(&(market as u16).to_le_bytes());
        req.extend_from_slice(&code_buf);
        req.extend_from_slice(&0u32.to_le_bytes()); // reserved

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 4 {
            return Ok(vec![]);
        }

        let num = parse_u16_le(&data, 0, "minute count")?;
        let Some(pos) = Self::skip_minute_quote_header(&data, market, &code_buf) else {
            return Ok(vec![]);
        };
        let price_divisor = quote_price_divisor(market, code);
        Self::parse_minute_records(py, &data, pos, num, price_divisor)
    }

    // ===============================================================
    //  get_history_minute_time_data  —  历史分时数据
    // ===============================================================
    /// Get minute-by-minute price/volume data for a historical date.
    /// date: YYYYMMDD format integer, e.g. 20260101
    pub fn get_history_minute_time_data(
        &mut self,
        py: Python<'_>,
        market: u8,
        code: &str,
        date: u32,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let code_buf = Self::code_bytes(code);

        // Packet: 0c 01 30 00 01 01 0d 00 0d 00 b4 0f <I B 6s>
        let mut req = Vec::with_capacity(23);
        req.extend_from_slice(&[0x0c, 0x01, 0x30, 0x00, 0x01, 0x01, 0x0d, 0x00, 0x0d, 0x00]);
        req.extend_from_slice(&CMD_ID_HISTORY_MINUTE_TIME.to_le_bytes());
        req.extend_from_slice(&date.to_le_bytes());
        req.push(market);
        req.extend_from_slice(&code_buf);

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 2 {
            return Ok(vec![]);
        }

        let num = parse_u16_le(&data, 0, "history minute count")?;
        let pos = 6; // skip 2 bytes count + 4 bytes unknown (pytdx: pos += 6)
        let price_divisor = quote_price_divisor(market, code);
        Self::parse_minute_records(py, &data, pos, num, price_divisor)
    }

    // ===============================================================
    //  get_transaction_data  —  分笔成交
    // ===============================================================
    pub fn get_transaction_data(
        &mut self,
        py: Python<'_>,
        market: u8,
        code: &str,
        start: u16,
        count: u16,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let code_buf = Self::code_bytes(code);

        // Packet: 0c 17 08 01 01 01 0e 00 0e 00 c5 0f <H6sHH>
        let mut req: Vec<u8> = vec![0x0c, 0x17, 0x08, 0x01, 0x01, 0x01, 0x0e, 0x00, 0x0e, 0x00];
        req.extend_from_slice(&CMD_ID_TRANSACTION.to_le_bytes());
        req.extend_from_slice(&(market as u16).to_le_bytes());
        req.extend_from_slice(&code_buf);
        req.extend_from_slice(&start.to_le_bytes());
        req.extend_from_slice(&count.to_le_bytes());

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 2 {
            return Ok(vec![]);
        }

        let num = parse_u16_le(&data, 0, "tick count")?;
        let price_divisor = tick_price_divisor(market, code);
        let mut pos: usize = 2;
        let mut last_price: i64 = 0;
        let mut results = Vec::with_capacity(num as usize);

        'record: for _ in 0..num {
            let (hour, minute, price_raw, vol, new_pos) = match Self::read_tick_prefix(&data, pos) {
                Some(v) => v,
                None => break,
            };
            pos = new_pos;

            let (num_trades, p3) = read_price!('record, &data, pos);
            pos = p3;
            let (buyorsell, p4) = read_price!('record, &data, pos);
            pos = p4;
            let (_reserved, p5) = read_price!('record, &data, pos);
            pos = p5;

            // F9: a truncated continuation can push pos past the buffer end;
            // drop the incomplete record instead of emitting garbage.
            if pos > data.len() {
                break;
            }

            last_price = last_price.wrapping_add(price_raw);

            let dict = pyo3::types::PyDict::new(py);
            dict.set_item("time", format!("{:02}:{:02}", hour, minute))?;
            dict.set_item("price", (last_price as f64) / price_divisor)?;
            dict.set_item("vol", vol)?;
            dict.set_item("num", num_trades)?;
            dict.set_item("buyorsell", buyorsell)?;

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }

    // ===============================================================
    //  get_history_transaction_data  —  历史分笔成交
    // ===============================================================
    /// Get tick-level transaction data for a historical date.
    /// date: YYYYMMDD format integer, e.g. 20260101
    pub fn get_history_transaction_data(
        &mut self,
        py: Python<'_>,
        market: u8,
        code: &str,
        start: u16,
        count: u16,
        date: u32,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let code_buf = Self::code_bytes(code);

        // Packet: 0c 01 30 01 00 01 12 00 12 00 b5 0f <I H 6s H H>
        let mut req = Vec::with_capacity(28);
        req.extend_from_slice(&[0x0c, 0x01, 0x30, 0x01, 0x00, 0x01, 0x12, 0x00, 0x12, 0x00]);
        req.extend_from_slice(&CMD_ID_HISTORY_TRANSACTION.to_le_bytes());
        req.extend_from_slice(&date.to_le_bytes());
        req.extend_from_slice(&(market as u16).to_le_bytes());
        req.extend_from_slice(&code_buf);
        req.extend_from_slice(&start.to_le_bytes());
        req.extend_from_slice(&count.to_le_bytes());

        let data = self.send_and_recv(py, &req)?;

        if data.len() < 2 {
            return Ok(vec![]);
        }

        let num = parse_u16_le(&data, 0, "history tick count")?;
        let price_divisor = tick_price_divisor(market, code);
        let mut pos = 6; // skip 2 bytes count + 4 bytes unknown
        let mut last_price: i64 = 0;

        let mut results = Vec::with_capacity(num as usize);

        'record: for _ in 0..num {
            if pos >= data.len() {
                break;
            }

            let (hour, minute, price_raw, vol, new_pos) = match Self::read_tick_prefix(&data, pos) {
                Some(v) => v,
                None => break,
            };
            pos = new_pos;

            let (buyorsell, p3) = read_price!('record, &data, pos);
            pos = p3;
            let (_reserved, p4) = read_price!('record, &data, pos);
            pos = p4;

            // F9: truncated record — stop instead of emitting zero-filled data.
            if pos > data.len() {
                break;
            }

            last_price = last_price.wrapping_add(price_raw);

            let dict = pyo3::types::PyDict::new(py);
            dict.set_item("time", format!("{:02}:{:02}", hour, minute))?;
            dict.set_item("price", (last_price as f64) / price_divisor)?;
            dict.set_item("vol", vol)?;
            dict.set_item("buyorsell", buyorsell)?;

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }
}

// ---------------------------------------------------------------
//  Shared bar / minute / tick helpers
// ---------------------------------------------------------------
impl TdxClient {
    /// Build the K-line request packet shared by `get_security_bars` and
    /// `get_index_bars`: both use command 0x052D with the identical layout.
    pub(super) fn build_bars_request(
        category: u16,
        market: u8,
        code: &str,
        start: u16,
        count: u16,
    ) -> Vec<u8> {
        let code_buf = Self::code_bytes(code);
        let mut req = Vec::with_capacity(38);
        req.extend_from_slice(&0x10c_u16.to_le_bytes());
        req.extend_from_slice(&0x01016408_u32.to_le_bytes());
        req.extend_from_slice(&0x1c_u16.to_le_bytes()); // data length: 28 bytes
        req.extend_from_slice(&0x1c_u16.to_le_bytes()); // data length (dup)
        req.extend_from_slice(&CMD_ID_BARS.to_le_bytes());
        req.extend_from_slice(&(market as u16).to_le_bytes());
        req.extend_from_slice(&code_buf);
        req.extend_from_slice(&category.to_le_bytes());
        req.extend_from_slice(&1u16.to_le_bytes()); // unknown flag
        req.extend_from_slice(&start.to_le_bytes());
        req.extend_from_slice(&count.to_le_bytes());
        req.extend_from_slice(&0u32.to_le_bytes()); // reserved
        req.extend_from_slice(&0u32.to_le_bytes()); // reserved
        req.extend_from_slice(&0u16.to_le_bytes()); // reserved
        req
    }

    /// Read the four cumulative price diffs (open/close/high/low) of a K-line
    /// record, shared by security and index bars.
    fn read_bar_diffs(data: &[u8], pos: usize) -> (i64, i64, i64, i64, usize) {
        let (open_diff, p1) = get_price(data, pos);
        let (close_diff, p2) = get_price(data, p1);
        let (high_diff, p3) = get_price(data, p2);
        let (low_diff, p4) = get_price(data, p3);
        (open_diff, close_diff, high_diff, low_diff, p4)
    }

    /// Reconstruct absolute OHLC prices from a record's diffs and the previous
    /// record's close base (`pre_diff_base`). Uses `wrapping_add` consistently
    /// so debug builds never panic on hostile varints.
    pub(super) fn bar_prices(
        open_diff: i64,
        close_diff: i64,
        high_diff: i64,
        low_diff: i64,
        base: i64,
    ) -> (f64, f64, f64, f64, i64) {
        let open_abs = open_diff.wrapping_add(base);
        let open = (open_abs as f64) / 1000.0;
        let close_abs = open_abs.wrapping_add(close_diff);
        let close = (close_abs as f64) / 1000.0;
        let high = (open_abs.wrapping_add(high_diff) as f64) / 1000.0;
        let low = (open_abs.wrapping_add(low_diff) as f64) / 1000.0;
        (open, high, low, close, close_abs)
    }

    /// Build the datetime/OHLC/vol/amount dict shared by security and index bars.
    fn bar_dict<'py>(
        py: Python<'py>,
        dt_str: &str,
        prices: (f64, f64, f64, f64),
        vol: f64,
        amount: f64,
    ) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
        let (open, high, low, close) = prices;
        let dict = pyo3::types::PyDict::new(py);
        dict.set_item("datetime", dt_str)?;
        dict.set_item("open", open)?;
        dict.set_item("high", high)?;
        dict.set_item("low", low)?;
        dict.set_item("close", close)?;
        dict.set_item("vol", vol)?;
        dict.set_item("amount", amount)?;
        Ok(dict)
    }

    /// Skip the variable-length 3-level quote summary header that live TDX
    /// `0x051d` servers embed immediately after `num(2B) + reserved(2B)`:
    /// `market(1B) + code(6B) + active1(2B) + 9 varints + amount(4B) + 4 varints
    /// + 12 varints (3-level bid/ask) + trailing(2B)`.
    ///
    /// Returns `Some(4)` for legacy payloads without that header, or `None` if
    /// an embedded header is truncated.
    pub(super) fn skip_minute_quote_header(
        data: &[u8],
        market: u8,
        code_buf: &[u8; 6],
    ) -> Option<usize> {
        let mut pos = 4;
        if data.len() < 13 || data[4] != market || &data[5..11] != code_buf {
            return Some(pos);
        }
        pos += 9; // market(1) + code(6) + active1(2)
        for _ in 0..9 {
            let (_, next) = get_price_checked(data, pos)?;
            pos = next;
        }
        pos = pos.checked_add(4)?; // amount(4)
        if pos > data.len() {
            return None;
        }
        for _ in 0..4 {
            let (_, next) = get_price_checked(data, pos)?;
            pos = next;
        }
        for _ in 0..12 {
            let (_, next) = get_price_checked(data, pos)?;
            pos = next;
        }
        pos = pos.checked_add(2)?; // trailing(2)
        if pos > data.len() {
            return None;
        }
        Some(pos)
    }

    /// Parse the minute-record array shared by `get_minute_time_data` and
    /// `get_history_minute_time_data`.
    pub(super) fn parse_minute_records(
        py: Python<'_>,
        data: &[u8],
        mut pos: usize,
        num: u16,
        price_divisor: f64,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let mut last_price: i64 = 0;
        let mut results = Vec::with_capacity(num as usize);

        'record: for _ in 0..num {
            if pos >= data.len() {
                break;
            }

            let (price_raw, p1) = read_price!('record, &data, pos);
            pos = p1;
            let (_reserved, p2) = read_price!('record, &data, pos);
            pos = p2;
            let (vol, p3) = read_price!('record, &data, pos);
            pos = p3;

            // F9: truncated record — stop instead of emitting zero-filled data.
            if pos > data.len() {
                break;
            }

            last_price = last_price.wrapping_add(price_raw);

            let dict = pyo3::types::PyDict::new(py);
            dict.set_item("price", (last_price as f64) / price_divisor)?;
            dict.set_item("vol", vol)?;

            results.push(dict.into_any().unbind());
        }

        Ok(results)
    }

    /// Shared prefix of a tick (分笔) record: HH:MM time, cumulative price
    /// diff and volume.
    pub(super) fn read_tick_prefix(data: &[u8], pos: usize) -> Option<(u32, u32, i64, i64, usize)> {
        let (hour, minute, p) = get_time(data, pos)?;
        let (price_raw, p1) = get_price_checked(data, p)?;
        let (vol, p2) = get_price_checked(data, p1)?;
        Some((hour, minute, price_raw, vol, p2))
    }
}
