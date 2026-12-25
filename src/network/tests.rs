use super::*;

// ---- parse_u16_le / parse_u32_le / parse_f32_le (F16) ----

#[test]
fn parse_u16_le_ok() {
    assert_eq!(parse_u16_le(&[0x34, 0x12], 0, "x").unwrap(), 0x1234);
    assert_eq!(
        parse_u16_le(&[0xFF, 0x34, 0x12, 0xFF], 1, "x").unwrap(),
        0x1234
    );
    assert_eq!(parse_u16_le(&[0xFF, 0xFF], 0, "x").unwrap(), u16::MAX);
}

#[test]
fn parse_u16_le_malformed() {
    assert!(parse_u16_le(&[], 0, "x").is_err());
    assert!(parse_u16_le(&[0x01], 0, "x").is_err()); // 1 < 2 bytes
    assert!(parse_u16_le(&[0x01, 0x02], 1, "x").is_err()); // offset past end
    assert!(parse_u16_le(&[0x01, 0x02], usize::MAX, "x").is_err()); // no overflow panic
}

#[test]
fn parse_u32_le_ok() {
    assert_eq!(
        parse_u32_le(&[0x78, 0x56, 0x34, 0x12], 0, "x").unwrap(),
        0x1234_5678
    );
    assert_eq!(
        parse_u32_le(&[0xAA, 0x78, 0x56, 0x34, 0x12], 1, "x").unwrap(),
        0x1234_5678
    );
}

#[test]
fn parse_u32_le_malformed() {
    assert!(parse_u32_le(&[], 0, "x").is_err());
    assert!(parse_u32_le(&[0x01, 0x02, 0x03], 0, "x").is_err()); // 3 < 4 bytes
    assert!(parse_u32_le(&[0x01, 0x02, 0x03, 0x04], 1, "x").is_err());
    assert!(parse_u32_le(&[0x01, 0x02, 0x03, 0x04], usize::MAX, "x").is_err());
}

#[test]
fn parse_f32_le_ok_and_malformed() {
    let bytes = 1.5_f32.to_le_bytes();
    assert_eq!(parse_f32_le(&bytes, 0, "f").unwrap(), 1.5_f32);
    let mut prefixed = vec![0xAA];
    prefixed.extend_from_slice(&bytes);
    assert_eq!(parse_f32_le(&prefixed, 1, "f").unwrap(), 1.5_f32);
    assert!(parse_f32_le(&[], 0, "f").is_err());
    assert!(parse_f32_le(&[0x01, 0x02, 0x03], 0, "f").is_err());
    assert!(parse_f32_le(&bytes, usize::MAX, "f").is_err());
}

// ---- code_bytes (F16) ----

#[test]
fn code_bytes_exact_and_padding() {
    assert_eq!(TdxClient::code_bytes("600036"), *b"600036");
    assert_eq!(TdxClient::code_bytes("1"), [b'1', 0, 0, 0, 0, 0]);
    assert_eq!(TdxClient::code_bytes(""), [0u8; 6]);
}

#[test]
fn code_bytes_truncation() {
    // Longer than 6 bytes: keep only the first 6 (pytdx <6s> behavior).
    assert_eq!(TdxClient::code_bytes("6000361234"), *b"600036");
    assert_eq!(TdxClient::code_bytes("0000000000"), *b"000000");
}

// ---- shared protocol helpers (bars / minute / tick) ----

#[test]
fn bars_request_byte_exact() {
    // Hand-built expected packet for (category=9, market=1, "600036", 0, 100).
    let expected: Vec<u8> = vec![
        0x0c, 0x01, // 0x010c u16
        0x08, 0x64, 0x01, 0x01, // 0x01016408 u32
        0x1c, 0x00, // data length: 28 bytes
        0x1c, 0x00, // data length (dup)
        0x2d, 0x05, // CMD_ID_BARS (0x052d)
        0x01, 0x00, // market = 1 (u16)
        b'6', b'0', b'0', b'0', b'3', b'6', // code, 6 bytes
        0x09, 0x00, // category = 9
        0x01, 0x00, // unknown flag
        0x00, 0x00, // start = 0
        0x64, 0x00, // count = 100
        0x00, 0x00, 0x00, 0x00, // reserved
        0x00, 0x00, 0x00, 0x00, // reserved
        0x00, 0x00, // reserved
    ];
    let req = TdxClient::build_bars_request(9, 1, "600036", 0, 100);
    assert_eq!(req.len(), 38);
    assert_eq!(req, expected);

    // Short code zero-padded, long code truncated; start/count little-endian.
    let req = TdxClient::build_bars_request(0, 0, "1", 5, 800);
    assert_eq!(&req[14..20], &[b'1', 0, 0, 0, 0, 0]);
    assert_eq!(&req[24..26], &5u16.to_le_bytes());
    assert_eq!(&req[26..28], &800u16.to_le_bytes());
    let req = TdxClient::build_bars_request(4, 1, "0000011234", 0, 1);
    assert_eq!(&req[14..20], b"000001");
}

#[test]
fn bar_prices_hand_computed() {
    // First record (base 0): open=10.0, close=10.5, high=11.2, low=9.7.
    assert_eq!(
        TdxClient::bar_prices(10_000, 500, 1_200, -300, 0),
        (10.0, 11.2, 9.7, 10.5, 10_500)
    );
    // Chained record: base = previous close (10500).
    assert_eq!(
        TdxClient::bar_prices(-200, 100, 300, -400, 10_500),
        (10.3, 10.6, 9.9, 10.4, 10_400)
    );
    // Negative base: diffs can drive prices below zero.
    assert_eq!(
        TdxClient::bar_prices(2_000, -1_000, 500, -2_000, -5_000),
        (-3.0, -2.5, -5.0, -4.0, -4_000)
    );
    // Large base near i64::MAX with sane diffs: no overflow.
    let base = i64::MAX - 1_000;
    let (open, high, low, close, new_base) = TdxClient::bar_prices(100, 100, 200, -100, base);
    assert_eq!(new_base, i64::MAX - 800);
    assert_eq!(open, ((i64::MAX - 900) as f64) / 1000.0);
    assert_eq!(high, ((i64::MAX - 700) as f64) / 1000.0);
    assert_eq!(low, ((i64::MAX - 1_000) as f64) / 1000.0);
    assert_eq!(close, ((i64::MAX - 800) as f64) / 1000.0);
}

#[test]
fn parse_minute_records_synthetic_truncated_and_wrapping() {
    // Records are price/reserved/vol varints; all values here fit one byte.
    // rec1: +10, 0, 30 | rec2: -5, 0, 40 | rec3: +20, 0, 50
    let data = [0x0A, 0x00, 0x1E, 0x45, 0x00, 0x28, 0x14, 0x00, 0x32];
    Python::initialize();
    Python::attach(|py| {
        let field = |rec: &Py<PyAny>, key: &str| -> f64 {
            rec.bind(py)
                .cast::<pyo3::types::PyDict>()
                .unwrap()
                .get_item(key)
                .unwrap()
                .unwrap()
                .extract()
                .unwrap()
        };

        // Cumulative price: 10, 10-5=5, 5+20=25 (scaled /100).
        let records = TdxClient::parse_minute_records(py, &data, 0, 3, 100.0).unwrap();
        assert_eq!(records.len(), 3);
        let prices: Vec<f64> = records.iter().map(|r| field(r, "price")).collect();
        let vols: Vec<f64> = records.iter().map(|r| field(r, "vol")).collect();
        assert_eq!(prices, vec![0.10, 0.05, 0.25]);
        assert_eq!(vols, vec![30.0, 40.0, 50.0]);

        // `pos` offset is honored (call sites pass header end / 6).
        let mut prefixed = vec![0xFF; 4];
        prefixed.extend_from_slice(&data);
        let records = TdxClient::parse_minute_records(py, &prefixed, 4, 3, 100.0).unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(field(&records[0], "price"), 0.10);

        // num larger than the buffer: stop at end, no zero-filled records.
        let records = TdxClient::parse_minute_records(py, &data, 0, 5, 100.0).unwrap();
        assert_eq!(records.len(), 3);

        // Truncated mid-record (vol missing): drop the partial record.
        let records = TdxClient::parse_minute_records(py, &data[..5], 0, 2, 100.0).unwrap();
        assert_eq!(records.len(), 1);

        // Truncated varint continuation: same drop behavior.
        let records =
            TdxClient::parse_minute_records(py, &[0x0A, 0x00, 0x1E, 0x80], 0, 2, 100.0).unwrap();
        assert_eq!(records.len(), 1);

        // Empty buffer / zero count.
        assert!(TdxClient::parse_minute_records(py, &[], 0, 3, 100.0)
            .unwrap()
            .is_empty());
        assert!(TdxClient::parse_minute_records(py, &data, 0, 0, 100.0)
            .unwrap()
            .is_empty());

        // Wrapping accumulation: i64::MAX then +1 wraps to i64::MIN.
        let mut wrap_data = vec![0xBF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01];
        wrap_data.extend_from_slice(&[0x00, 0x01]); // reserved=0, vol=1
        wrap_data.extend_from_slice(&[0x01, 0x00, 0x01]); // price=+1, reserved=0, vol=1
        let records = TdxClient::parse_minute_records(py, &wrap_data, 0, 2, 100.0).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(field(&records[0], "price"), (i64::MAX as f64) / 100.0);
        assert_eq!(field(&records[1], "price"), (i64::MIN as f64) / 100.0);
    });
}

#[test]
fn read_tick_prefix_normal_and_truncated() {
    // 09:30 = 570 minutes, price diff +10, vol 30.
    let mut data = (9u16 * 60 + 30).to_le_bytes().to_vec();
    data.extend_from_slice(&[0x0A, 0x1E]);
    assert_eq!(
        TdxClient::read_tick_prefix(&data, 0),
        Some((9, 30, 10, 30, 4))
    );
    // Offset start.
    let mut prefixed = vec![0xFF, 0xFF];
    prefixed.extend_from_slice(&data);
    assert_eq!(
        TdxClient::read_tick_prefix(&prefixed, 2),
        Some((9, 30, 10, 30, 6))
    );
    // Truncation at every stage returns None (caller breaks its loop).
    assert_eq!(TdxClient::read_tick_prefix(&[], 0), None);
    assert_eq!(TdxClient::read_tick_prefix(&[0x00], 0), None); // time needs 2 bytes
    assert_eq!(TdxClient::read_tick_prefix(&data[..2], 0), None); // no price
    assert_eq!(TdxClient::read_tick_prefix(&data[..3], 0), None); // no vol
    // Truncated price continuation: pos runs past end, next read fails.
    assert_eq!(TdxClient::read_tick_prefix(&[0x3A, 0x02, 0x80], 0), None);
}

// ---- quotes_packet_len overflow guard (F6-rust / F16) ----

#[test]
fn quotes_packet_len_normal() {
    assert_eq!(quotes_packet_len(1).unwrap(), 19);
    assert_eq!(quotes_packet_len(80).unwrap(), 572); // G1 batch size
    // Largest stock_len whose payload still fits u16: 9360*7+12 = 65532.
    assert_eq!(quotes_packet_len(9360).unwrap(), 65532);
}

#[test]
fn quotes_packet_len_overflow_rejected() {
    // 9361*7+12 = 65539 > u16::MAX: must error, not truncate.
    assert!(quotes_packet_len(9361).is_err());
    assert!(quotes_packet_len(100_000).is_err());
    // usize multiplication overflow must also error, not panic.
    assert!(quotes_packet_len(usize::MAX).is_err());
    assert!(quotes_packet_len(usize::MAX / 7 + 1).is_err());
}

// ---- resolve_addr (F22) ----

#[test]
fn resolve_addr_ip_literal() {
    let addrs = resolve_addr("127.0.0.1:7709").unwrap();
    assert_eq!(addrs.len(), 1);
    assert_eq!(addrs[0].ip().to_string(), "127.0.0.1");
    assert_eq!(addrs[0].port(), 7709);
}

#[test]
fn resolve_addr_invalid() {
    assert!(resolve_addr("not an address").is_err());
    assert!(resolve_addr("127.0.0.1").is_err()); // missing port
    assert!(resolve_addr("127.0.0.1:99999").is_err()); // port out of range
    assert!(resolve_addr("").is_err());
}

// ---- loopback helpers (offline: 127.0.0.1 only) ----

/// Create a connected (client, server) TcpStream pair on loopback.
fn loopback_pair() -> (TcpStream, TcpStream) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let client = TcpStream::connect(addr).unwrap();
    let (server, _) = listener.accept().unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    (client, server)
}

/// Build a 16-byte response header with the given zip/unzip sizes.
fn make_header(zip_size: u16, unzip_size: u16) -> [u8; RESP_HEADER_LEN] {
    let mut h = [0u8; RESP_HEADER_LEN];
    h[12..14].copy_from_slice(&zip_size.to_le_bytes());
    h[14..16].copy_from_slice(&unzip_size.to_le_bytes());
    h
}

// ---- drain_setup_response (F10) ----

#[test]
fn drain_reads_fragmented_header_and_exact_body() {
    let (mut client, mut server) = loopback_pair();
    let body = [0x11u8; 5];
    let marker = 0x42u8;
    let writer = std::thread::spawn(move || {
        let header = make_header(5, 5);
        // Deliver the header in two fragments with a pause so a single
        // read() would previously have returned a partial header.
        server.write_all(&header[..7]).unwrap();
        server.flush().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        server.write_all(&header[7..]).unwrap();
        server.write_all(&body).unwrap();
        server.write_all(&[marker]).unwrap();
        server.flush().unwrap();
    });
    drain_setup_response(&mut client).unwrap();
    // The drain must consume exactly header+body: the marker is next.
    let mut next = [0u8; 1];
    client.read_exact(&mut next).unwrap();
    assert_eq!(next[0], marker);
    writer.join().unwrap();
}

#[test]
fn drain_zero_body() {
    let (mut client, mut server) = loopback_pair();
    let header = make_header(0, 0);
    server.write_all(&header).unwrap();
    server.write_all(&[0x77]).unwrap();
    drain_setup_response(&mut client).unwrap();
    let mut next = [0u8; 1];
    client.read_exact(&mut next).unwrap();
    assert_eq!(next[0], 0x77);
}

#[test]
fn drain_propagates_error_on_partial_header() {
    let (mut client, mut server) = loopback_pair();
    server.write_all(&[0u8; 8]).unwrap();
    drop(server);
    assert!(drain_setup_response(&mut client).is_err());
}

#[test]
fn drain_propagates_error_on_partial_body() {
    let (mut client, mut server) = loopback_pair();
    let header = make_header(10, 10);
    server.write_all(&header).unwrap();
    server.write_all(&[0u8; 4]).unwrap(); // only 4 of 10 body bytes
    drop(server);
    assert!(drain_setup_response(&mut client).is_err());
}

// ---- read_response framing ----

#[test]
fn read_response_uncompressed() {
    let (mut client, mut server) = loopback_pair();
    let body: Vec<u8> = (0..50u8).collect();
    let header = make_header(body.len() as u16, body.len() as u16);
    server.write_all(&header).unwrap();
    server.write_all(&body).unwrap();
    let got = TdxClient::read_response(&mut client).unwrap();
    assert_eq!(got, body);
}

#[test]
fn read_response_zlib_compressed() {
    let (mut client, mut server) = loopback_pair();
    let original: Vec<u8> = (0..200u8).map(|i| i % 7).collect();
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&original).unwrap();
    let compressed = enc.finish().unwrap();
    assert_ne!(compressed.len(), original.len());
    let header = make_header(compressed.len() as u16, original.len() as u16);
    server.write_all(&header).unwrap();
    server.write_all(&compressed).unwrap();
    let got = TdxClient::read_response(&mut client).unwrap();
    assert_eq!(got, original);
}

// ---- connect_and_handshake (F10 + F22 integration, loopback mock) ----

/// Mock TDX server: answers the two setup commands with empty responses.
fn mock_handshake_server(listener: std::net::TcpListener) {
    let (mut sock, _) = listener.accept().unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    for cmd_len in [13usize, 13] {
        let mut cmd = vec![0u8; cmd_len];
        sock.read_exact(&mut cmd).unwrap();
        sock.write_all(&make_header(0, 0)).unwrap();
    }
}

#[test]
fn connect_and_handshake_success() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || mock_handshake_server(listener));
    let stream = TdxClient::connect_and_handshake(&format!("127.0.0.1:{}", addr.port())).unwrap();
    assert!(stream.nodelay().unwrap()); // F22: TCP_NODELAY enabled
    server.join().unwrap();
}

#[test]
fn connect_and_handshake_fails_cleanly_on_broken_handshake() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut cmd = [0u8; 13];
        sock.read_exact(&mut cmd).unwrap();
        // Reply with a partial header, then close: connect must fail.
        sock.write_all(&[0u8; 6]).unwrap();
    });
    let result = TdxClient::connect_and_handshake(&format!("127.0.0.1:{}", addr.port()));
    assert!(result.is_err());
    server.join().unwrap();
}

#[test]
fn connect_and_handshake_refused() {
    // Bind then drop the listener so the port is (almost certainly) closed.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let result = TdxClient::connect_and_handshake(&format!("127.0.0.1:{}", addr.port()));
    assert!(result.is_err());
}

#[test]
fn send_and_recv_clears_stream_on_error() {
    let (client_stream, server_stream) = loopback_pair();
    drop(server_stream);

    let mut client = TdxClient {
        stream: Some(client_stream),
    };

    Python::initialize();
    Python::attach(|py| {
        let err = client.send_and_recv(py, &[0x01, 0x02]).unwrap_err();
        assert!(
            !err.is_instance_of::<pyo3::exceptions::PyConnectionError>(py)
                || err.to_string() != "ConnectionError: Not connected"
        );
        assert!(client.stream.is_none());

        let reuse_err = client.send_and_recv(py, &[0x01, 0x02]).unwrap_err();
        assert!(reuse_err.is_instance_of::<pyo3::exceptions::PyConnectionError>(py));
        assert!(reuse_err.to_string().contains("Not connected"));
    });
}

#[test]
fn get_security_quotes_empty_disconnected_returns_empty() {
    let mut client = TdxClient::new();
    Python::initialize();
    Python::attach(|py| {
        let res = client.get_security_quotes(py, vec![]).unwrap();
        assert!(res.is_empty());
    });
}

// ---- BUG-01 / BUG-03 regression tests ----

#[test]
fn price_divisor_matrix() {
    // 2 decimals: A-shares, indices, SZ B-shares
    for (m, c) in [
        (1, "600519"),
        (1, "688981"),
        (1, "000001"),
        (0, "000001"),
        (0, "300750"),
        (0, "399001"),
        (0, "200011"),
    ] {
        assert_eq!(price_decimal_point(m, c), 2, "market={m} code={c}");
        assert_eq!(quote_price_divisor(m, c), 100.0);
        assert_eq!(tick_price_divisor(m, c), 100.0);
    }

    // 3 decimals: ETFs, LOFs, SH B-shares
    for (m, c) in [
        (1, "510050"),
        (1, "501001"),
        (1, "520001"),
        (1, "560001"),
        (1, "588000"),
        (1, "900901"),
        (0, "159915"),
        (0, "160105"),
        (0, "184801"),
    ] {
        assert_eq!(price_decimal_point(m, c), 3, "market={m} code={c}");
        assert_eq!(quote_price_divisor(m, c), 1_000.0);
        assert_eq!(tick_price_divisor(m, c), 1_000.0);
    }

    // 4 decimals: bonds & repos (quotes/minute /10000, ticks /1000)
    for (m, c) in [
        (1, "110081"),
        (1, "113042"),
        (1, "019003"),
        (1, "204001"),
        (0, "123104"),
        (0, "127030"),
        (0, "131810"),
    ] {
        assert_eq!(price_decimal_point(m, c), 4, "market={m} code={c}");
        assert_eq!(quote_price_divisor(m, c), 10_000.0);
        assert_eq!(tick_price_divisor(m, c), 1_000.0);
    }
}

#[test]
fn skip_minute_quote_header_legacy_and_embedded() {
    let code = *b"600519";

    // Legacy payload without embedded quote summary header stays at offset 4.
    let legacy = vec![0x01, 0x00, 0x00, 0x00, 0x0A, 0x00, 0x1E];
    assert_eq!(
        TdxClient::skip_minute_quote_header(&legacy, 1, &code),
        Some(4)
    );

    // Embedded 3-level quote summary header:
    // num(2) + res(2) + market(1) + code(6) + active1(2)
    // + 9 varints + amount(4) + 4 varints + 12 varints + trailing(2)
    let mut embedded = vec![0x01, 0x00, 0x00, 0x00, 1];
    embedded.extend_from_slice(&code);
    embedded.extend_from_slice(&[0x00, 0x00]); // active1
    embedded.extend(std::iter::repeat_n(0x00u8, 9)); // 9 single-byte varints
    embedded.extend_from_slice(&[0x00; 4]); // amount
    embedded.extend(std::iter::repeat_n(0x00u8, 4)); // 4 single-byte varints
    embedded.extend(std::iter::repeat_n(0x00u8, 12)); // 3-level bid/ask
    embedded.extend_from_slice(&[0x00, 0x00]); // trailing
    let header_end = embedded.len();
    embedded.extend_from_slice(&[0x0A, 0x00, 0x1E]); // first minute record

    assert_eq!(
        TdxClient::skip_minute_quote_header(&embedded, 1, &code),
        Some(header_end)
    );

    // Truncated embedded header returns None instead of decoding garbage.
    let truncated = &embedded[..header_end - 1];
    assert_eq!(
        TdxClient::skip_minute_quote_header(truncated, 1, &code),
        None
    );

    // Different market byte does not match embedded header.
    assert_eq!(
        TdxClient::skip_minute_quote_header(&embedded, 0, &code),
        Some(4)
    );
}

#[test]
fn parse_minute_records_custom_divisor() {
    // price_raw = 2826 encoded as varint:
    // byte0: bit6=0 (+), bit5..0 = 2826 & 0x3f = 10 -> 0x80 | 10 = 0x8a
    // byte1: 2826 >> 6 = 44 (0x2c)
    let data = [0x8A, 0x2C, 0x00, 0x05];
    Python::initialize();
    Python::attach(|py| {
        let field = |rec: &Py<PyAny>, key: &str| -> f64 {
            rec.bind(py)
                .cast::<pyo3::types::PyDict>()
                .unwrap()
                .get_item(key)
                .unwrap()
                .unwrap()
                .extract()
                .unwrap()
        };

        let r3 = TdxClient::parse_minute_records(py, &data, 0, 1, 1_000.0).unwrap();
        assert_eq!(field(&r3[0], "price"), 2.826);
        assert_eq!(field(&r3[0], "vol"), 5.0);

        let r4 = TdxClient::parse_minute_records(py, &data, 0, 1, 10_000.0).unwrap();
        assert_eq!(field(&r4[0], "price"), 0.2826);
    });
}
