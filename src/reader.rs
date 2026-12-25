//! TDX VIPDOC binary file reader
//!
//! Parses .day (daily bar) and .lc1/.lc5 (minute bar) files from TDX vipdoc directory.
//! Each daily record is 32 bytes; each minute record is also 32 bytes but with a different layout.

use pyo3::prelude::*;
use std::io::ErrorKind;

// ---- Daily Bar (.day file) ----
// 32 bytes per record, little-endian:
//   date:     u32  (YYYYMMDD as integer)
//   open:     u32  (price in 分/百, needs coefficient)
//   high:     u32
//   low:      u32
//   close:    u32
//   amount:   f32  (turnover in yuan)
//   volume:   u32  (shares traded)
//   _reserved: u32

const DAILY_RECORD_SIZE: usize = 32;

struct DailyBar {
    date: String,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    amount: f64,
    volume: f64,
}

fn read_file_bytes(filepath: &str) -> PyResult<Vec<u8>> {
    std::fs::read(filepath).map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            pyo3::exceptions::PyFileNotFoundError::new_err(format!("File not found: {}", filepath))
        } else {
            pyo3::exceptions::PyIOError::new_err(format!("Cannot read file: {}", e))
        }
    })
}

/// Read daily bars from a .day file. Returns a list of dicts.
///
/// Each dict has keys: date, open, high, low, close, amount, volume.
/// Price values are multiplied by the given `price_coeff` (default 0.01 → 分→元).
/// Volume values are multiplied by `vol_coeff` (default 0.01); amount is passed through unscaled.
#[pyfunction]
#[pyo3(signature = (filepath, price_coeff=0.01, vol_coeff=0.01))]
pub fn read_daily_bars(
    py: Python<'_>,
    filepath: &str,
    price_coeff: f64,
    vol_coeff: f64,
) -> PyResult<Vec<Py<PyAny>>> {
    let bars = py.detach(|| -> PyResult<Vec<DailyBar>> {
        let data = read_file_bytes(filepath)?;
        let record_count = data.len() / DAILY_RECORD_SIZE;
        let mut out = Vec::with_capacity(record_count);

        for chunk in data.as_chunks::<DAILY_RECORD_SIZE>().0 {
            let date = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let open = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            let high = u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
            let low = u32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
            let close = u32::from_le_bytes([chunk[16], chunk[17], chunk[18], chunk[19]]);
            let amount = f32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
            let volume = u32::from_le_bytes([chunk[24], chunk[25], chunk[26], chunk[27]]);
            // chunk[28..32] is reserved

            let date_str = format!(
                "{}-{:02}-{:02}",
                date / 10000,
                (date % 10000) / 100,
                date % 100,
            );

            out.push(DailyBar {
                date: date_str,
                open: open as f64 * price_coeff,
                high: high as f64 * price_coeff,
                low: low as f64 * price_coeff,
                close: close as f64 * price_coeff,
                amount: amount as f64,
                volume: volume as f64 * vol_coeff,
            });
        }

        Ok(out)
    })?;

    let mut results = Vec::with_capacity(bars.len());
    for bar in bars {
        let dict = pyo3::types::PyDict::new(py);
        dict.set_item("date", &bar.date)?;
        dict.set_item("open", bar.open)?;
        dict.set_item("high", bar.high)?;
        dict.set_item("low", bar.low)?;
        dict.set_item("close", bar.close)?;
        dict.set_item("amount", bar.amount)?;
        dict.set_item("volume", bar.volume)?;

        results.push(dict.into_any().unbind());
    }

    Ok(results)
}

// ---- Minute Bar (.lc1 / .lc5 file) ----
// 32 bytes per record, little-endian:
//   date:    u16  (bit-packed: year = (raw_date >> 11) + 2004, lower 11 bits = MM * 100 + DD)
//   time:    u16  (minutes since midnight: hour * 60 + minute)
//   open:    f32
//   high:    f32
//   low:     f32
//   close:   f32
//   amount:  f32
//   volume:  u32

const MINUTE_RECORD_SIZE: usize = 32;

struct MinuteBar {
    datetime: String,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    amount: f64,
    volume: f64,
}

/// Read minute bars from a .lc1 or .lc5 file. Returns a list of dicts.
///
/// Each dict has keys: datetime, open, high, low, close, amount, volume.
#[pyfunction]
#[pyo3(signature = (filepath,))]
pub fn read_minute_bars(py: Python<'_>, filepath: &str) -> PyResult<Vec<Py<PyAny>>> {
    let bars = py.detach(|| -> PyResult<Vec<MinuteBar>> {
        let data = read_file_bytes(filepath)?;
        let record_count = data.len() / MINUTE_RECORD_SIZE;
        let mut out = Vec::with_capacity(record_count);

        for chunk in data.as_chunks::<MINUTE_RECORD_SIZE>().0 {
            let raw_date = u16::from_le_bytes([chunk[0], chunk[1]]);
            let raw_time = u16::from_le_bytes([chunk[2], chunk[3]]);

            // TDX minute date encoding (same as protocol.rs get_datetime):
            // year  = (raw_date >> 11) + 2004
            // lower 11 bits = MM * 100 + DD (decimal-packed)
            let year = (raw_date >> 11) + 2004;
            let month = ((raw_date & 0x7FF) / 100) as u32;
            let day = ((raw_date & 0x7FF) % 100) as u32;

            let hour = raw_time / 60;
            let minute = raw_time % 60;

            let open = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            let high = f32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
            let low = f32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
            let close = f32::from_le_bytes([chunk[16], chunk[17], chunk[18], chunk[19]]);
            let amount = f32::from_le_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
            let volume = u32::from_le_bytes([chunk[24], chunk[25], chunk[26], chunk[27]]);
            // chunk[28..32] is reserved

            let datetime_str = format!("{}-{:02}-{:02} {:02}:{:02}", year, month, day, hour, minute);

            out.push(MinuteBar {
                datetime: datetime_str,
                open: open as f64,
                high: high as f64,
                low: low as f64,
                close: close as f64,
                amount: amount as f64,
                volume: volume as f64,
            });
        }

        Ok(out)
    })?;

    let mut results = Vec::with_capacity(bars.len());
    for bar in bars {
        let dict = pyo3::types::PyDict::new(py);
        dict.set_item("datetime", &bar.datetime)?;
        dict.set_item("open", bar.open)?;
        dict.set_item("high", bar.high)?;
        dict.set_item("low", bar.low)?;
        dict.set_item("close", bar.close)?;
        dict.set_item("amount", bar.amount)?;
        dict.set_item("volume", bar.volume)?;

        results.push(dict.into_any().unbind());
    }

    Ok(results)
}
