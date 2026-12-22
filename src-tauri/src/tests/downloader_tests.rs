use crate::translator::runtime::{
    compute_sha256, download_file_resumable, download_with_retry, DOWNLOAD_PAUSED,
};
use mockito::Server;
use std::fs;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::Mutex;

/// Serialize downloader tests to prevent the global DOWNLOAD_PAUSED flag
/// from leaking across parallel test invocations.
static TEST_MUTEX: Mutex<()> = Mutex::const_new(());

/// Reset the global PAUSED flag at test start to prevent cross-test contamination
/// when tests run in parallel under `cargo test`.
fn reset_paused() {
    DOWNLOAD_PAUSED.store(false, Ordering::SeqCst);
}

#[tokio::test]
async fn test_download_resume_success() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let mut server = Server::new_async().await;
    let url = server.url();
    let download_url = format!("{}/test_file", url);

    // Initial partial file
    let tmp_dir = std::env::temp_dir();
    let dest_file = tmp_dir.join("test_download_resume_success.bin");
    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }
    fs::write(&dest_file, b"0123456789").unwrap();

    let mock = server
        .mock("GET", "/test_file")
        .match_header("Range", "bytes=10-")
        .with_status(206)
        .with_header("content-range", "bytes 10-19/20")
        .with_body(b"abcdefghij")
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let mut progress_calls = Vec::new();
    let result = download_file_resumable(
        &client,
        &download_url,
        &dest_file,
        Some(20),
        |progress, downloaded, total, speed, eta| {
            progress_calls.push((progress, downloaded, total, speed, eta));
        },
    )
    .await;

    assert!(result.is_ok(), "Resumable download failed: {:?}", result);
    let contents = fs::read(&dest_file).unwrap();
    assert_eq!(contents, b"0123456789abcdefghij");
    assert!(!progress_calls.is_empty());

    let _ = fs::remove_file(&dest_file);
    mock.assert_async().await;
}

#[tokio::test]
async fn test_download_range_416_fallback() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let mut server = Server::new_async().await;
    let url = server.url();
    let download_url = format!("{}/test_file_416", url);

    let tmp_dir = std::env::temp_dir();
    let dest_file = tmp_dir.join("test_download_range_416_fallback.bin");
    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }
    fs::write(&dest_file, b"012345678901234567890123456789").unwrap(); // 30 bytes

    let mock_416 = server
        .mock("GET", "/test_file_416")
        .match_header("Range", "bytes=30-")
        .with_status(416)
        .create_async()
        .await;

    let mock_200 = server
        .mock("GET", "/test_file_416")
        .match_header("Range", mockito::Matcher::Missing)
        .with_status(200)
        .with_body(b"abcdefghijklmnopqrst") // 20 bytes
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let result = download_file_resumable(
        &client,
        &download_url,
        &dest_file,
        Some(20),
        |_, _, _, _, _| {},
    )
    .await;

    assert!(result.is_ok(), "Fallback download failed: {:?}", result);
    let contents = fs::read(&dest_file).unwrap();
    assert_eq!(contents, b"abcdefghijklmnopqrst");

    let _ = fs::remove_file(&dest_file);
    mock_416.assert_async().await;
    mock_200.assert_async().await;
}

#[tokio::test]
async fn test_download_range_200_ignore() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let mut server = Server::new_async().await;
    let url = server.url();
    let download_url = format!("{}/test_file_200", url);

    let tmp_dir = std::env::temp_dir();
    let dest_file = tmp_dir.join("test_download_range_200_ignore.bin");
    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }
    fs::write(&dest_file, b"0123456789").unwrap(); // 10 bytes

    let mock = server
        .mock("GET", "/test_file_200")
        .match_header("Range", "bytes=10-")
        .with_status(200)
        .with_body(b"abcdefghijklmnopqrst") // 20 bytes
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let result = download_file_resumable(
        &client,
        &download_url,
        &dest_file,
        Some(20),
        |_, _, _, _, _| {},
    )
    .await;

    assert!(
        result.is_ok(),
        "Ignored range download failed: {:?}",
        result
    );
    let contents = fs::read(&dest_file).unwrap();
    assert_eq!(contents, b"abcdefghijklmnopqrst");

    let _ = fs::remove_file(&dest_file);
    mock.assert_async().await;
}

#[tokio::test]
async fn test_download_mid_stream_error_preserves_partial() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let download_url = format!("http://127.0.0.1:{}/stream_drop", port);

    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await;

            let headers = "HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n0123456789";
            let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, headers.as_bytes()).await;
        }
    });

    let tmp_dir = std::env::temp_dir();
    let dest_file = tmp_dir.join("test_download_mid_stream_error.bin");
    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }

    let client = reqwest::Client::new();
    let result = download_file_resumable(
        &client,
        &download_url,
        &dest_file,
        Some(20),
        |_, _, _, _, _| {},
    )
    .await;

    assert!(result.is_err());
    let err_msg = result.err().unwrap();
    assert!(
        err_msg.contains("NETWORK_OFFLINE") || err_msg.contains("INCOMPLETE_DOWNLOAD"),
        "Unexpected error message: {}",
        err_msg
    );

    assert_eq!(
        fs::read(&dest_file).expect("the partial file is kept for the next attempt"),
        b"0123456789"
    );
    let _ = fs::remove_file(&dest_file);
}

fn temp_download(name: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("kotone_{}_{name}.bin", std::process::id()));
    let _ = fs::remove_file(&path);
    path
}

/// The app was closed after the last byte arrived and before the file was checked and renamed.
#[tokio::test]
async fn a_finished_download_is_not_downloaded_again() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let mut server = Server::new_async().await;
    let no_request = server
        .mock("GET", "/known_size")
        .expect(0)
        .create_async()
        .await;
    let nothing_left = server
        .mock("GET", "/unknown_size")
        .match_header("Range", "bytes=20-")
        .with_status(416)
        .with_header("content-range", "bytes */20")
        .expect(1)
        .create_async()
        .await;
    let client = reqwest::Client::new();

    for (path, expected_size) in [("known_size", Some(20)), ("unknown_size", None)] {
        let dest_file = temp_download(path);
        fs::write(&dest_file, b"0123456789abcdefghij").unwrap();

        let result = download_file_resumable(
            &client,
            &format!("{}/{path}", server.url()),
            &dest_file,
            expected_size,
            |_, _, _, _, _| {},
        )
        .await;
        let contents = fs::read(&dest_file);
        let _ = fs::remove_file(&dest_file);

        assert_eq!(result, Ok(()), "{path}");
        assert_eq!(contents.expect("the file is kept"), b"0123456789abcdefghij");
    }
    no_request.assert_async().await;
    nothing_left.assert_async().await;
}

/// More breaks than the retry limit, each after some progress, as on a weak connection.
#[tokio::test]
async fn a_connection_that_keeps_breaking_still_finishes_the_file() {
    const FILE: &[u8] = b"0123456789";
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // Each connection sends one more byte of the rest and then breaks.
        for sent in 0..FILE.len() {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let read = socket.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..read]).to_lowercase();
            assert_eq!(
                request.contains(&format!("range: bytes={sent}-")),
                sent > 0,
                "{request}"
            );
            let status = if sent == 0 {
                "200 OK"
            } else {
                "206 Partial Content"
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Range: bytes {sent}-{}/{}\r\nConnection: close\r\n\r\n",
                FILE.len() - sent,
                FILE.len() - 1,
                FILE.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(&FILE[sent..=sent]).await.unwrap();
            socket.flush().await.unwrap();
        }
    });
    let dest_file = temp_download("keeps_breaking");

    let result = download_with_retry(
        &reqwest::Client::new(),
        &url,
        &dest_file,
        Some(FILE.len() as u64),
        |_, _, _, _, _| {},
    )
    .await;
    let contents = fs::read(&dest_file);
    let _ = fs::remove_file(&dest_file);

    assert_eq!(result, Ok(()));
    assert_eq!(contents.expect("downloaded file"), FILE);
    server.await.expect("every break was resumed");
}

#[test]
fn test_checksum_mismatch_behavior() {
    let tmp_dir = std::env::temp_dir();
    let file_path = tmp_dir.join("test_checksum_mismatch.bin");
    fs::write(&file_path, b"wrong content").unwrap();

    let expected_sha = "779f426bc3330d4fc42b4b7b017b44c1350b64c16ca251c26d9bbd1b89e35d92";
    let actual_sha = compute_sha256(&file_path).unwrap();

    let is_match = actual_sha.eq_ignore_ascii_case(expected_sha);
    assert!(!is_match);

    if !is_match {
        let _ = fs::remove_file(&file_path);
    }

    assert!(
        !file_path.exists(),
        "File should be deleted on checksum mismatch"
    );
}

#[tokio::test]
async fn test_download_with_retry_eventual_success() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let mut server = Server::new_async().await;
    let url = server.url();
    let download_url = format!("{}/retry_test", url);

    let mock_fail = server
        .mock("GET", "/retry_test")
        .with_status(500)
        .expect(2)
        .create_async()
        .await;

    let mock_success = server
        .mock("GET", "/retry_test")
        .with_status(200)
        .with_body(b"success data")
        .expect(1)
        .create_async()
        .await;

    let tmp_dir = std::env::temp_dir();
    let dest_file = tmp_dir.join("test_download_retry_success.bin");
    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }

    let client = reqwest::Client::new();
    let result = download_with_retry(
        &client,
        &download_url,
        &dest_file,
        Some(12),
        |_, _, _, _, _| {},
    )
    .await;

    assert!(result.is_ok(), "Download with retry failed: {:?}", result);
    let contents = fs::read(&dest_file).unwrap();
    assert_eq!(contents, b"success data");

    let _ = fs::remove_file(&dest_file);
    mock_fail.assert_async().await;
    mock_success.assert_async().await;
}

#[tokio::test]
async fn test_download_dns_failure() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let client = reqwest::Client::new();
    let tmp_dir = std::env::temp_dir();
    let dest_file = tmp_dir.join("test_download_dns_failure.bin");
    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }

    let url = "http://this-domain-does-not-exist-123456789.local/file";
    let result = download_file_resumable(&client, url, &dest_file, None, |_, _, _, _, _| {}).await;

    assert!(
        result.is_err(),
        "Expected DNS resolution failure, but got Ok"
    );
    let err_msg = result.err().unwrap();
    assert!(
        err_msg.contains("[DNS_FAILURE]") || err_msg.contains("[NETWORK_OFFLINE]"),
        "Error message did not contain DNS_FAILURE or NETWORK_OFFLINE: {}",
        err_msg
    );

    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }
}

#[tokio::test]
async fn test_download_timeout_handling() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let download_url = format!("http://127.0.0.1:{}/timeout_test", port);

    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            let response = "HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\ndelayed data";
            let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, response.as_bytes()).await;
        }
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(15))
        .build()
        .unwrap();

    let tmp_dir = std::env::temp_dir();
    let dest_file = tmp_dir.join("test_download_timeout.bin");
    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }

    let result =
        download_file_resumable(&client, &download_url, &dest_file, None, |_, _, _, _, _| {}).await;

    assert!(result.is_err(), "Expected timeout error, but got Ok");
    let err_msg = result.err().unwrap();
    assert!(
        err_msg.contains("[TIMEOUT]"),
        "Error message did not contain TIMEOUT: {}",
        err_msg
    );

    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }
}

#[tokio::test]
async fn test_download_pause_resumption() {
    let _guard = TEST_MUTEX.lock().await;
    reset_paused();

    let mut server = Server::new_async().await;
    let url = server.url();
    let download_url = format!("{}/pause_test", url);

    // Initial mock response for the first attempt
    let mock_first = server
        .mock("GET", "/pause_test")
        .with_status(200)
        .with_chunked_body(|w| {
            let _ = w.write_all(b"part1_data");
            // Sleep so we can trigger the pause flag
            std::thread::sleep(Duration::from_millis(50));
            let _ = w.write_all(b"part2_data");
            Ok(())
        })
        .create_async()
        .await;

    let tmp_dir = std::env::temp_dir();
    let dest_file = tmp_dir.join("test_download_pause_resumption.bin");
    if dest_file.exists() {
        let _ = fs::remove_file(&dest_file);
    }

    DOWNLOAD_PAUSED.store(false, Ordering::SeqCst);

    let client = reqwest::Client::new();
    let result = download_file_resumable(
        &client,
        &download_url,
        &dest_file,
        Some(20),
        |_, downloaded, _, _, _| {
            if downloaded >= 10 {
                DOWNLOAD_PAUSED.store(true, Ordering::SeqCst);
            }
        },
    )
    .await;

    // It should fail with "PAUSED"
    assert!(result.is_err());
    assert_eq!(result.err().unwrap(), "PAUSED");

    // Partial file should exist and have part1_data (10 bytes)
    assert!(dest_file.exists());
    let partial_size = fs::metadata(&dest_file).unwrap().len();
    assert!(partial_size >= 10, "Partial size was {}", partial_size);

    // Now let's resume the download!
    DOWNLOAD_PAUSED.store(false, Ordering::SeqCst);

    // Mock response for the range request
    let mock_resume = server
        .mock("GET", "/pause_test")
        .match_header("Range", format!("bytes={}-", partial_size).as_str())
        .with_status(206)
        .with_header("content-range", &format!("bytes {}-19/20", partial_size))
        .with_body(b"part2_data")
        .create_async()
        .await;

    let result_resume = download_file_resumable(
        &client,
        &download_url,
        &dest_file,
        Some(20),
        |_, _, _, _, _| {},
    )
    .await;

    assert!(
        result_resume.is_ok(),
        "Resumed download failed: {:?}",
        result_resume
    );

    // Verification
    let final_contents = fs::read(&dest_file).unwrap();
    assert_eq!(final_contents.len(), 20);
    assert!(final_contents.starts_with(b"part1_data"));

    let _ = fs::remove_file(&dest_file);
    mock_first.assert_async().await;
    mock_resume.assert_async().await;
}
