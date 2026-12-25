use flate2::read::ZlibDecoder;
use pyo3::prelude::*;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const CONNECT_TIMEOUT: u64 = 5;
const READ_TIMEOUT: u64 = 10;
const WRITE_TIMEOUT: u64 = 10;

// --- Protocol constants ---
// Response header is always 16 bytes: 12-byte preamble + 2-byte zip_size + 2-byte unzip_size.
const RESP_HEADER_LEN: usize = 16;

// Setup command 1: initial handshake (0x9318)
const SETUP_CMD1: [u8; 13] = [
    0x0c, 0x02, 0x18, 0x93, 0x00, 0x01, 0x03, 0x00, 0x03, 0x00, 0x0d, 0x00, 0x01,
];
// Setup command 2: secondary handshake (0x9418)
const SETUP_CMD2: [u8; 13] = [
    0x0c, 0x02, 0x18, 0x94, 0x00, 0x01, 0x03, 0x00, 0x03, 0x00, 0x0d, 0x00, 0x02,
];
// Note: SETUP_CMD3 (0x9918 / 0x0fdb, legacy broker OEM signature) is
// intentionally omitted because official TDX HQ servers reject it with
// "客户端与行情主站不匹配,不能使用!" and then return empty payloads.

// K-line bars request command
pub(super) const CMD_ID_BARS: u16 = 0x052d;

// XDXR (除权除息) request command
pub(super) const CMD_ID_XDXR: u16 = 0x000f;

// Transaction (分笔成交) request command
pub(super) const CMD_ID_TRANSACTION: u16 = 0x0fc5;

// Security quotes (实时行情快照) command
pub(super) const CMD_ID_QUOTES: u32 = 0x5053e;

// Company info category (F10 目录) command
pub(super) const CMD_ID_F10_CATEGORY: u16 = 0x02cf;

// Company info content (F10 内容) command
pub(super) const CMD_ID_F10_CONTENT: u16 = 0x02d0;

// Finance info (财务信息) command
pub(super) const CMD_ID_FINANCE: u16 = 0x0010;

// Security count (获取证券数量) command
pub(super) const CMD_ID_SECURITY_COUNT: u16 = 0x044e;

// Security list (获取证券列表) command
pub(super) const CMD_ID_SECURITY_LIST: u16 = 0x0450;

// Minute time data (当日分时数据) command
pub(super) const CMD_ID_MINUTE_TIME: u16 = 0x051d;

// History minute time data (历史分时数据) command
pub(super) const CMD_ID_HISTORY_MINUTE_TIME: u16 = 0x0fb4;

// History transaction data (历史分笔成交) command
pub(super) const CMD_ID_HISTORY_TRANSACTION: u16 = 0x0fb5;

// Block info meta (板块元数据) command
pub(super) const CMD_ID_BLOCK_META: u16 = 0x02c5;

// Block info data (板块详情) command
pub(super) const CMD_ID_BLOCK_DATA: u16 = 0x06b9;

/// Read one TDX varint field inside a record loop, breaking the loop (via the
/// label passed as first argument) when the buffer is exhausted. `get_price`
/// silently returns `(0, pos)` at end-of-buffer, which would emit zero-filled
/// garbage records on a truncated response; `get_price_checked` returns `None`
/// there instead. The label must be passed explicitly because macro hygiene
/// hides call-site labels from the macro body. (F9)
macro_rules! read_price {
    ($label:lifetime, $data:expr, $pos:expr) => {
        match $crate::protocol::get_price_checked($data, $pos) {
            Some(v) => v,
            None => break $label,
        }
    };
}

/// Parse a little-endian u16 from a byte slice at the given offset.
/// Returns a `PyRuntimeError` (instead of panicking) when the slice is too short.
pub(super) fn parse_u16_le(data: &[u8], offset: usize, field: &str) -> PyResult<u16> {
    offset
        .checked_add(2)
        .and_then(|end| data.get(offset..end))
        .and_then(|s| s.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err(format!("Malformed {} data", field))
        })
}

/// Parse a little-endian u32 from a byte slice at the given offset.
/// Returns a `PyRuntimeError` (instead of panicking) when the slice is too short.
pub(super) fn parse_u32_le(data: &[u8], offset: usize, field: &str) -> PyResult<u32> {
    offset
        .checked_add(4)
        .and_then(|end| data.get(offset..end))
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err(format!("Malformed {} data", field))
        })
}

/// Parse a little-endian f32 from a byte slice at the given offset.
/// Returns a `PyRuntimeError` (instead of panicking) when the slice is too short.
pub(super) fn parse_f32_le(data: &[u8], offset: usize, field: &str) -> PyResult<f32> {
    offset
        .checked_add(4)
        .and_then(|end| data.get(offset..end))
        .and_then(|s| s.try_into().ok())
        .map(f32::from_le_bytes)
        .ok_or_else(|| {
            pyo3::exceptions::PyRuntimeError::new_err(format!("Malformed {} data", field))
        })
}

/// Compute the quotes request payload length (`stock_len * 7 + 12`) without
/// silent u16 truncation. Returns `PyValueError` when it cannot fit the wire
/// field (or when `stock_len` itself exceeds u16). (F6-rust)
pub(super) fn quotes_packet_len(stock_len: usize) -> PyResult<u16> {
    let len = stock_len
        .checked_mul(7)
        .and_then(|v| v.checked_add(12))
        .ok_or_else(|| {
            pyo3::exceptions::PyValueError::new_err(format!(
                "Too many stocks in one quotes request: {} (length overflow)",
                stock_len
            ))
        })?;
    if len > u16::MAX as usize {
        return Err(pyo3::exceptions::PyValueError::new_err(format!(
            "Too many stocks in one quotes request: {} (packet payload {} bytes exceeds u16 max {})",
            stock_len, len, u16::MAX
        )));
    }
    if stock_len > u16::MAX as usize {
        return Err(pyo3::exceptions::PyValueError::new_err(format!(
            "Too many stocks in one quotes request: {} (exceeds u16 max {})",
            stock_len, u16::MAX
        )));
    }
    Ok(len as u16)
}

/// Price decimal precision for quotes, intraday minute data, and tick streams.
/// Verified live against Tencent Finance across 19 SH/SZ instruments:
/// - 4 decimals (bonds & repos): SH 01/02/10..20; SZ 10..14
/// - 3 decimals (funds & SH B-shares): SH 50/51/52/56/58/90; SZ 15/16/18
/// - 2 decimals (A-shares, indices, SZ B-shares): everything else
pub(super) fn price_decimal_point(market: u8, code: &str) -> u8 {
    let prefix = code.get(..2).unwrap_or(code);
    match market {
        1 => match prefix {
            "01" | "02" | "10" | "11" | "12" | "13" | "14" | "15" | "16" | "17" | "18" | "19"
            | "20" => 4,
            "50" | "51" | "52" | "56" | "58" | "90" => 3,
            _ => 2,
        },
        0 => match prefix {
            "10" | "11" | "12" | "13" | "14" => 4,
            "15" | "16" | "18" => 3,
            _ => 2,
        },
        _ => 2,
    }
}

/// Wire divisor for `get_security_quotes`, `get_minute_time_data`, and
/// `get_history_minute_time_data`.
pub(super) fn quote_price_divisor(market: u8, code: &str) -> f64 {
    match price_decimal_point(market, code) {
        4 => 10_000.0,
        3 => 1_000.0,
        _ => 100.0,
    }
}

/// Wire divisor for `get_transaction_data` and `get_history_transaction_data`.
/// Live TDX ticks encode 4-decimal bond/repo prices at 1/1000 instead of 1/10000,
/// while 3-decimal funds and SH B-shares remain at 1/1000.
pub(super) fn tick_price_divisor(market: u8, code: &str) -> f64 {
    match price_decimal_point(market, code) {
        4 | 3 => 1_000.0,
        _ => 100.0,
    }
}

/// Decode a GBK-encoded byte slice to a String.
/// Falls back to replacement characters if GBK decoding fails.
pub(super) fn decode_gbk(bytes: &[u8]) -> String {
    let (cow, _, _) = encoding_rs::GBK.decode(bytes);
    cow.into_owned()
}

/// Resolve an address string ("host:port", IP literal or hostname) into
/// candidate socket addresses.
/// NOTE: DNS resolution itself is blocking; callers must run this off the GIL
/// (inside `py.detach`, pyo3 0.27's renamed `allow_threads`). (F22)
fn resolve_addr(addr: &str) -> PyResult<Vec<std::net::SocketAddr>> {
    let addrs: Vec<std::net::SocketAddr> = addr
        .to_socket_addrs()
        .map_err(|e| {
            pyo3::exceptions::PyValueError::new_err(format!("Invalid address '{}': {}", addr, e))
        })?
        .collect();
    if addrs.is_empty() {
        return Err(pyo3::exceptions::PyValueError::new_err(format!(
            "No addresses resolved for '{}'",
            addr
        )));
    }
    Ok(addrs)
}

/// Drain a setup response: read the full 16-byte header, then read+discard the
/// body. Errors are PROPAGATED: a broken handshake must fail `connect` cleanly.
/// Using a single `read()` for the header could leave the body in the socket on
/// TCP fragmentation, desyncing every later response. (F10)
fn drain_setup_response(stream: &mut TcpStream) -> std::io::Result<()> {
    let mut header = [0u8; RESP_HEADER_LEN];
    stream.read_exact(&mut header)?;
    let zip_size = u16::from_le_bytes([header[12], header[13]]);
    if zip_size > 0 {
        let mut buf = vec![0u8; zip_size as usize];
        stream.read_exact(&mut buf)?;
    }
    Ok(())
}

#[pyclass]
pub struct TdxClient {
    pub(super) stream: Option<TcpStream>,
}

#[pymethods]
impl TdxClient {
    #[new]
    pub fn new() -> Self {
        TdxClient { stream: None }
    }

    pub fn connect(&mut self, py: Python<'_>, ip: &str, port: u16) -> PyResult<bool> {
        let addr = format!("{}:{}", ip, port);
        // F13: DNS resolution, TCP connect and the handshake are all blocking;
        // run them with the GIL released so other Python threads keep running.
        let stream = py.detach(|| Self::connect_and_handshake(&addr))?;
        self.stream = Some(stream);
        Ok(true)
    }

    pub fn disconnect(&mut self, py: Python<'_>) -> PyResult<()> {
        if let Some(stream) = self.stream.take() {
            py.detach(|| {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            });
        }
        Ok(())
    }
}

// ---------------------------------------------------------------
//  Shared private helpers on TdxClient
// ---------------------------------------------------------------
impl TdxClient {
    /// Blocking connect + handshake. Runs entirely off the GIL (see `connect`).
    /// Resolves the address (IP literal or hostname), tries each resolved
    /// SocketAddr with a connect timeout, enables TCP_NODELAY, sets socket
    /// timeouts, then performs the 2-step setup handshake. (F22, F10, F13)
    fn connect_and_handshake(addr: &str) -> PyResult<TcpStream> {
        let addrs = resolve_addr(addr)?;
        let mut last_err: Option<std::io::Error> = None;
        let mut connected: Option<TcpStream> = None;
        for sock_addr in addrs {
            match TcpStream::connect_timeout(&sock_addr, Duration::from_secs(CONNECT_TIMEOUT)) {
                Ok(s) => {
                    connected = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let mut stream = connected.ok_or_else(|| {
            pyo3::exceptions::PyConnectionError::new_err(format!(
                "Connect failed: {}",
                last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "no address to connect".to_string())
            ))
        })?;

        // F22: disable Nagle so small request packets are sent without delay.
        stream.set_nodelay(true).map_err(|e| {
            pyo3::exceptions::PyOSError::new_err(format!("Failed to set TCP_NODELAY: {}", e))
        })?;
        stream
            .set_read_timeout(Some(Duration::from_secs(READ_TIMEOUT)))
            .map_err(|e| {
                pyo3::exceptions::PyOSError::new_err(format!("Failed to set read timeout: {}", e))
            })?;
        stream
            .set_write_timeout(Some(Duration::from_secs(WRITE_TIMEOUT)))
            .map_err(|e| {
                pyo3::exceptions::PyOSError::new_err(format!("Failed to set write timeout: {}", e))
            })?;

        // Setup handshake sequence. Errors propagate so a broken handshake fails
        // connect cleanly instead of leaving the stream desynced. (F10)
        stream.write_all(&SETUP_CMD1)?;
        drain_setup_response(&mut stream)?;

        stream.write_all(&SETUP_CMD2)?;
        drain_setup_response(&mut stream)?;

        Ok(stream)
    }

    fn read_response(stream: &mut TcpStream) -> PyResult<Vec<u8>> {
        let mut header = [0u8; RESP_HEADER_LEN];
        stream.read_exact(&mut header)?;

        let zip_size = parse_u16_le(&header, 12, "response header")?;
        let unzip_size = parse_u16_le(&header, 14, "response header")?;

        let mut body = vec![0u8; zip_size as usize];
        if zip_size > 0 {
            stream.read_exact(&mut body)?;
        }

        if zip_size != unzip_size {
            let mut decoder = ZlibDecoder::new(&body[..]);
            let mut unzipped = vec![0u8; unzip_size as usize];
            decoder.read_exact(&mut unzipped)?;
            Ok(unzipped)
        } else {
            Ok(body)
        }
    }

    pub(super) fn require_stream(&mut self) -> PyResult<&mut TcpStream> {
        self.stream
            .as_mut()
            .ok_or_else(|| pyo3::exceptions::PyConnectionError::new_err("Not connected"))
    }

    pub(super) fn send_and_recv(&mut self, py: Python<'_>, req: &[u8]) -> PyResult<Vec<u8>> {
        let stream = self.require_stream()?;
        let res = py.detach(|| -> PyResult<Vec<u8>> {
            stream.write_all(req)?;
            Self::read_response(stream)
        });
        if res.is_err() {
            self.stream = None;
        }
        res
    }

    /// Build a 6-byte zero-padded stock code.
    pub(super) fn code_bytes(code: &str) -> [u8; 6] {
        let mut buf = [0u8; 6];
        let cd = code.as_bytes();
        let len = std::cmp::min(6, cd.len());
        buf[..len].copy_from_slice(&cd[..len]);
        buf
    }
}

mod bars;
mod market;
#[cfg(test)]
mod tests;
