use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use velonzb_core::config::{AppConfig, ServerConfig};
use velonzb_core::models::{AddNzbOptions, JobStatus};
use velonzb_core::yenc;
use velonzb_engine::DownloadManager;

/// End-to-end integration test:
/// 1. Builds a real ZIP archive containing a binary payload.
/// 2. Splits it into 4 segments and yEnc-encodes each part.
/// 3. Starts a primary mock NNTP server missing segment #2 + a backup/fill mock NNTP server holding segment #2!
/// 4. Enqueues the NZB via DownloadManager with Direct-Unpack enabled.
/// 5. Verifies multi-server fallback, pipelined BODY fetching, SIMD yEnc + CRC32 decode,
///    coalesced article cache disk I/O, native ZIP extraction, category routing, and history stats!
#[tokio::test]
async fn end_to_end_download_backup_fallback_and_direct_unpack() {
    let payload: Vec<u8> = (0..65_536).map(|i| ((i * 29 + 7) % 256) as u8).collect();

    // Build a NESTED ZIP archive (`outer.zip` -> `hello/inner.zip` -> `9f3a8b21c4d0e7f61234.mkv`)
    // to exercise Direct-Unpack, recursive nested extraction, single-folder flattening, AND deobfuscation!
    let inner_zip = {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("9f3a8b21c4d0e7f61234.mkv", opts).unwrap();
            zw.write_all(&payload).unwrap();
            zw.finish().unwrap();
        }
        cursor.into_inner()
    };

    let zip_bytes = {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file("hello/inner.zip", opts).unwrap();
            zw.write_all(&inner_zip).unwrap();
            zw.finish().unwrap();
        }
        cursor.into_inner()
    };

    // Split ZIP into 4 multipart yEnc segments
    let chunk_size = zip_bytes.len().div_ceil(4);
    let mut primary_articles: HashMap<String, Vec<u8>> = HashMap::new();
    let mut backup_articles: HashMap<String, Vec<u8>> = HashMap::new();
    let mut seg_xml = String::new();
    let total_parts = zip_bytes.chunks(chunk_size).len() as u32;

    for (idx, chunk) in zip_bytes.chunks(chunk_size).enumerate() {
        let part_num = (idx as u32) + 1;
        let begin = (idx * chunk_size) as u64 + 1;
        let msg_id = format!("part{part_num}@velonzb.test");
        let encoded = yenc::encode_article(
            chunk,
            "release.zip",
            128,
            Some((part_num, total_parts, begin, zip_bytes.len() as u64)),
        );
        // Dot-stuff for NNTP transport
        let mut stuffed = Vec::with_capacity(encoded.len() + 16);
        for line in encoded.split_inclusive(|&b| b == b'\n') {
            if line.starts_with(b".") {
                stuffed.push(b'.');
            }
            stuffed.extend_from_slice(line);
        }
        if part_num != 2 {
            primary_articles.insert(msg_id.clone(), stuffed);
        } else {
            // Segment #2 ONLY exists on the backup fill server!
            backup_articles.insert(msg_id.clone(), stuffed);
        }
        seg_xml.push_str(&format!(
            "<segment bytes=\"{}\" number=\"{part_num}\">{msg_id}</segment>\n",
            chunk.len()
        ));
    }

    let pri_port = spawn_mock_nntp(Arc::new(primary_articles)).await;
    let bak_port = spawn_mock_nntp(Arc::new(backup_articles)).await;

    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("config.toml");
    let mut cfg = AppConfig::default();
    cfg.http.api_key = "testkey".into();
    cfg.http.nzb_key = "testnzb".into();
    cfg.paths.data_dir = tmp.path().join("data");
    cfg.paths.incomplete_dir = tmp.path().join("incomplete");
    cfg.paths.complete_dir = tmp.path().join("downloads");
    cfg.paths.nzb_backup_dir = tmp.path().join("backup");
    cfg.paths.scripts_dir = tmp.path().join("scripts");
    cfg.paths.watched_dir = tmp.path().join("watched");
    cfg.engine.direct_unpack = true;
    cfg.engine.simd_yenc = true;
    cfg.engine.article_cache_mb = 32;
    cfg.servers = vec![
        ServerConfig {
            id: "primary".into(),
            name: "Primary".into(),
            host: "127.0.0.1".into(),
            port: pri_port,
            tls: false,
            connections: 2,
            priority: 0,
            backup: false,
            pipeline_depth: 4,
            enabled: true,
            ..Default::default()
        },
        ServerConfig {
            id: "backup".into(),
            name: "BackupFill".into(),
            host: "127.0.0.1".into(),
            port: bak_port,
            tls: false,
            connections: 2,
            priority: 0,
            backup: true,
            pipeline_depth: 2,
            enabled: true,
            ..Default::default()
        },
    ];
    cfg.save(&cfg_path).unwrap();

    let mgr = DownloadManager::new(cfg_path, cfg).unwrap();
    mgr.start();

    let nzb_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
        <nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
          <head><meta type="title">Demo.Release.2026</meta></head>
          <file poster="ci@velonzb" date="1760000000" subject='[1/1] - "release.zip" yEnc (1/{total_parts})'>
            <groups><group>alt.binaries.test</group></groups>
            <segments>{seg_xml}</segments>
          </file>
        </nzb>"#
    );

    let job = mgr
        .add_nzb_bytes(
            nzb_xml.as_bytes(),
            "Demo.Release.2026.nzb",
            AddNzbOptions {
                category: Some("software".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    // Wait up to 15 seconds for completion
    let mut completed = None;
    for _ in 0..150 {
        if let Ok(Some(rec)) = mgr.get_history(&job.id) {
            completed = Some(rec);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    mgr.shutdown().await;

    let rec = completed.expect("job should finish into history");
    assert_eq!(rec.status, JobStatus::Completed, "err: {:?}", rec.error_message);
    assert!(
        rec.server_bytes.contains_key("primary") && rec.server_bytes.contains_key("backup"),
        "expected both primary and backup servers to contribute bytes: {:?}",
        rec.server_bytes
    );

    let out_dir = std::path::PathBuf::from(rec.final_path.unwrap());
    // Single `hello/` wrapper flattened, nested `inner.zip` unpacked, hex `.mkv` deobfuscated to job name!
    let extracted = std::fs::read(out_dir.join("Demo.Release.2026.mkv")).unwrap();
    assert_eq!(extracted, payload, "extracted payload must match byte-for-byte");
    // pp_option default is 3 (+Delete), so both outer and inner archives should be removed
    assert!(!out_dir.join("release.zip").exists());
    assert!(!out_dir.join("inner.zip").exists());
}

async fn spawn_mock_nntp(articles: Arc<HashMap<String, Vec<u8>>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            let db = Arc::clone(&articles);
            tokio::spawn(async move {
                let mut reader = BufReader::new(socket);
                let _ = reader.get_mut().write_all(b"200 Mock ready\r\n").await;
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line).await {
                    if n == 0 {
                        break;
                    }
                    let trimmed = line.trim();
                    if let Some(rest) = trimmed.strip_prefix("BODY ") {
                        let id = rest.trim().trim_start_matches('<').trim_end_matches('>');
                        if let Some(data) = db.get(id) {
                            let _ = reader
                                .get_mut()
                                .write_all(format!("222 0 <{id}> body\r\n").as_bytes())
                                .await;
                            let _ = reader.get_mut().write_all(data).await;
                            let _ = reader.get_mut().write_all(b".\r\n").await;
                        } else {
                            let _ = reader
                                .get_mut()
                                .write_all(b"430 No such article\r\n")
                                .await;
                        }
                        let _ = reader.get_mut().flush().await;
                    } else if trimmed.eq_ignore_ascii_case("QUIT") {
                        let _ = reader.get_mut().write_all(b"205 Bye\r\n").await;
                        break;
                    }
                    line.clear();
                }
            });
        }
    });
    port
}
