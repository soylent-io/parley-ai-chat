use std::io::Write as _;

use super::*;
use crate::samples::png;

const PDF: &[u8] = b"%PDF-1.7\n";

fn sized(start: &[u8], size: u64) -> Vec<u8> {
    let mut bytes = start.to_vec();
    bytes.resize(usize::try_from(size).unwrap(), b' ');
    bytes
}

#[test]
fn size_limits() {
    let max = max_size(AttachmentKind::Text);
    assert!(prepare(sized(b"a", max), "a.txt".into(), None).is_ok());
    let error = prepare(sized(b"a", max + 1), "a.txt".into(), None).unwrap_err();
    assert_eq!(error.to_string(), "Text files can have at most 1 MB.");
    let max = max_size(AttachmentKind::Pdf);
    assert!(prepare(sized(PDF, max), "a.pdf".into(), None).is_ok());
    let error = prepare(sized(PDF, max + 1), "a.pdf".into(), None).unwrap_err();
    assert_eq!(error.to_string(), "PDFs can have at most 32 MB.");
    // Decoders ignore what follows the image.
    let max = max_size(AttachmentKind::Image);
    assert!(prepare(sized(&png(2, 1), max), "a.png".into(), None).is_ok());
    let error = prepare(sized(&png(2, 1), max + 1), "a.png".into(), None).unwrap_err();
    assert_eq!(error.to_string(), "Images can have at most 30 MB.");
    let error = prepare(vec![], "a.txt".into(), None).unwrap_err();
    assert!(matches!(error, AttachError::Empty));

    assert!(fits([MAX_TOTAL - 5, 2], 3));
    assert!(!fits([MAX_TOTAL - 5, 2], 4));
}

#[test]
fn large_files_are_rejected_unread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    for (start, kind) in [
        (PDF, Some(AttachmentKind::Pdf)),
        (b"text", Some(AttachmentKind::Text)),
        (b"PK\x03\x04\0", None),
    ] {
        let mut file = File::create(&path).unwrap();
        file.write_all(&sized(start, SNIFFED as u64)).unwrap();
        // Sparse.
        file.set_len(50 * MB).unwrap();
        match (read_file(&path, "a").unwrap_err(), kind) {
            (AttachError::TooLarge(kind), Some(expected)) => assert_eq!(kind, expected),
            (AttachError::Unsupported, None) => {}
            (error, _) => panic!("{error:?}"),
        }
    }
    let error = read_file(dir.path(), "a").unwrap_err();
    assert!(matches!(error, AttachError::Unsupported), "directory");
    let error = read_file(&dir.path().join("b"), "b").unwrap_err();
    assert!(matches!(error, AttachError::Unreadable(_)));
}

#[test]
fn media_types_of_text() {
    for (name, declared, expected) in [
        ("a.json", Some("text/x"), "application/json"),
        ("a", Some("text/x-rust"), "text/x-rust"),
        ("a", Some("application/pdf"), "text/plain"),
        ("a", None, "text/plain"),
    ] {
        let (_, info) = prepare(b"a".to_vec(), name.into(), declared).unwrap();
        assert_eq!(info.media_type, expected);
    }
}

fn stored_files(dir: &tempfile::TempDir) -> usize {
    fs::read_dir(dir.path().join("attachments"))
        .unwrap()
        .count()
}

#[tokio::test]
async fn contents_are_stored_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    for (bytes, name, kind, media_type) in [
        (png(2, 1), "a.png", AttachmentKind::Image, "image/png"),
        (
            PDF.to_vec(),
            "b.pdf",
            AttachmentKind::Pdf,
            "application/pdf",
        ),
        (b"text".to_vec(), "c", AttachmentKind::Text, "text/plain"),
    ] {
        let size = bytes.len() as u64;
        let stored = ingest_bytes(&store, bytes.clone(), name.into(), None);
        let attachment = stored.await.unwrap();
        assert_eq!(attachment.kind, kind);
        assert_eq!(attachment.media_type, media_type);
        assert_eq!(attachment.file_name, name);
        assert_eq!(attachment.byte_size, size);
        assert_eq!(fs::read(store.attachment_path(&attachment)).unwrap(), bytes);
    }
    assert_eq!(stored_files(&dir), 3);

    let path = dir.path().join("copy.png");
    fs::write(&path, png(2, 1)).unwrap();
    let copy = ingest_file(&store, &path).await.unwrap();
    assert_eq!(copy.file_name, "copy.png");
    let zip = ingest_bytes(&store, b"PK\x03\x04\0".to_vec(), "a.zip".into(), None);
    assert_eq!(
        zip.await.unwrap_err().to_string(),
        "Parley can attach images, PDFs and text files."
    );
    let long = sized(b"a", MB + 1);
    let long = ingest_bytes(&store, long, "a.txt".into(), None).await;
    assert!(matches!(long, Err(AttachError::TooLarge(_))));
    assert_eq!(stored_files(&dir), 3, "neither a copy nor a rejected file");
}

fn resource(media_type: Option<&str>, data: Data) -> Item {
    Item {
        file_name: "notes".into(),
        media_type: media_type.map(str::to_owned),
        data,
        source: Some(McpSource::McpResource {
            server_id: "s".into(),
            uri: "file:///notes".into(),
            mime_type: media_type.map(str::to_owned),
        }),
    }
}

#[tokio::test]
async fn resources_are_stored_with_their_source() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let text = |text: &str| Data::Text(text.into());
    for (media_type, data, kind, expected) in [
        (
            None,
            Data::Bytes(png(2, 1)),
            AttachmentKind::Image,
            "image/png",
        ),
        (
            Some("application/pdf"),
            Data::Bytes(PDF.into()),
            AttachmentKind::Pdf,
            "application/pdf",
        ),
        (
            Some("text/markdown"),
            Data::Bytes(b"# A".into()),
            AttachmentKind::Text,
            "text/markdown",
        ),
        (
            Some("application/x"),
            text("a"),
            AttachmentKind::Text,
            "application/x",
        ),
        (None, text("%PDF-1"), AttachmentKind::Text, "text/plain"),
    ] {
        let item = resource(media_type, data);
        let stored = ingest_item(&store, item.clone()).await.unwrap();
        assert_eq!((stored.kind, &*stored.media_type), (kind, expected));
        assert_eq!(stored.source, item.source);
    }
    for (data, expected) in [
        (
            Data::Bytes(b"PK\x03\x04\0".into()),
            "Parley can attach images, PDFs and text files.",
        ),
        (text(""), "The file is empty."),
        (
            text(&"a".repeat(1_000_001)),
            "The text has 1.1 MB; the limit is 1 MB.",
        ),
    ] {
        let refused = ingest_item(&store, resource(None, data)).await;
        assert_eq!(refused.unwrap_err().to_string(), expected);
    }
}

#[tokio::test]
async fn contents_are_shown_without_storing_them() {
    let show = |data, name: &str| {
        content(Item {
            file_name: name.into(),
            media_type: None,
            data,
            source: None,
        })
    };
    let image = show(Data::Bytes(png(3, 2)), "a").await.unwrap();
    assert!(matches!(image, Some(Content::Image(image)) if image.dimensions() == (3, 2)));
    let text = Some(Content::Text("hi".into()));
    assert_eq!(show(Data::Bytes(b"hi".to_vec()), "a").await.unwrap(), text);
    assert_eq!(show(Data::Text("hi".into()), "a").await.unwrap(), text);
    let pdf = Data::Bytes(b"%PDF-1.4".to_vec());
    assert_eq!(show(pdf, "a").await.unwrap(), None);
    let long = show(Data::Text("x".repeat(1_000_001)), "a").await;
    assert!(matches!(long, Err(AttachError::LongText(1_000_001))));
}
