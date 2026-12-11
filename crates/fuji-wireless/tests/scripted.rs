//! The library against a scripted camera: its replies are fixed bytes, and
//! what the library sent is checked afterwards.
use fujimod_fuji_wireless::{
    AUTOSAVE_VERSION, CAMERA_STATE, CLIENT_STATE, CORRECT_FILE_SIZE, Client, EVENTS, Error,
    begin_import, connect, download, object_handles, object_info,
};
use futures_lite::{
    future::block_on,
    io::{AsyncRead, AsyncWrite, Cursor},
};
use std::{
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

/// Replies from a cursor; writes into a shared buffer the test reads after.
struct Camera {
    replies: Cursor<Vec<u8>>,
    sent: Arc<Mutex<Vec<u8>>>,
}
impl AsyncRead for Camera {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.replies).poll_read(cx, bytes)
    }
}
impl AsyncWrite for Camera {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.sent.lock().unwrap().extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

fn container(kind: u16, code: u16, transaction: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = ((12 + payload.len()) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&transaction.to_le_bytes());
    out.extend_from_slice(payload);
    out
}
fn ok(transaction: u32) -> Vec<u8> {
    container(3, 0x2001, transaction, &[])
}
fn data(transaction: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = container(2, 0, transaction, payload);
    out.extend(ok(transaction));
    out
}
fn acknowledgement(name: &str) -> Vec<u8> {
    let mut body = 7u32.to_le_bytes().to_vec();
    body.extend_from_slice(&[0xab; 16]);
    for unit in name.encode_utf16().chain([0]) {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = ((8 + body.len()) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend(body);
    out
}
fn events(pairs: &[(u16, u32)]) -> Vec<u8> {
    let mut out = (pairs.len() as u16).to_le_bytes().to_vec();
    for (code, value) in pairs {
        out.extend_from_slice(&code.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}
fn string(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.push((units.len() + 1) as u8);
    for unit in units.iter().chain([&0]) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}
fn client() -> Client {
    Client {
        name: "FUJIMOD".into(),
        guid: [0x11; 16],
    }
}

#[test]
fn a_pc_auto_save_import_downloads_the_offered_photo() {
    let jpeg = [0xff, 0xd8, 0xff, 0xe1, 1, 2, 3, 0xff, 0xd9];
    let mut info = Vec::new();
    info.extend_from_slice(&0x0001_0001u32.to_le_bytes());
    info.extend_from_slice(&0x3801u16.to_le_bytes());
    info.extend_from_slice(&0u16.to_le_bytes());
    info.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
    info.extend_from_slice(&0u16.to_le_bytes());
    for value in [0u32; 7] {
        info.extend_from_slice(&value.to_le_bytes());
    }
    info.extend_from_slice(&0u16.to_le_bytes());
    info.extend_from_slice(&[0; 8]);
    for text in ["DSCF0001.JPG", "", "", ""] {
        string(&mut info, text);
    }
    let mut handles = 1u32.to_le_bytes().to_vec();
    handles.extend_from_slice(&5u32.to_le_bytes());

    let mut replies = acknowledgement("X100T");
    for part in [
        ok(1),
        data(2, &events(&[(CAMERA_STATE, 3)])),
        ok(3),
        data(4, &events(&[])),
        data(5, &2u32.to_le_bytes()),
        ok(6),
        ok(7),
        data(8, &handles),
        data(9, &info),
        data(10, &jpeg),
    ] {
        replies.extend(part);
    }
    let sent = Arc::new(Mutex::new(Vec::new()));
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: sent.clone(),
    };

    let (handles, info, bytes, name) = block_on(async {
        let (mut session, camera) = connect(camera, &client()).await.unwrap();
        begin_import(&mut session).await.unwrap();
        let handles = object_handles(&mut session).await.unwrap();
        let info = object_info(&mut session, handles[0]).await.unwrap();
        let bytes = download(&mut session, handles[0]).await.unwrap();
        (handles, info, bytes, camera.name)
    });
    assert_eq!(name, "X100T");
    assert_eq!(handles, [5]);
    assert_eq!(info.filename, "DSCF0001.JPG");
    assert_eq!(bytes, jpeg);

    let sent = sent.lock().unwrap();
    let (request, mut rest) = sent.split_at(82);
    assert_eq!(
        &request[0..12],
        [82, 0, 0, 0, 1, 0, 0, 0, 0xf2, 0xe4, 0x53, 0x8f]
    );
    assert_eq!(
        &request[28..42],
        "FUJIMOD"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    );
    let mut commands = Vec::new();
    while !rest.is_empty() {
        let length = u32::from_le_bytes(rest[0..4].try_into().unwrap()) as usize;
        let kind = u16::from_le_bytes([rest[4], rest[5]]);
        let code = u16::from_le_bytes([rest[6], rest[7]]);
        let transaction = u32::from_le_bytes(rest[8..12].try_into().unwrap());
        commands.push((kind, code, transaction, rest[12..length].to_vec()));
        rest = &rest[length..];
    }
    let p = |value: u16| u32::from(value).to_le_bytes().to_vec();
    assert_eq!(
        commands,
        [
            (1, 0x1002, 1, 1u32.to_le_bytes().to_vec()),
            (1, 0x1015, 2, p(EVENTS)),
            (1, 0x1016, 3, p(CLIENT_STATE)),
            (2, 0x1016, 3, 3u16.to_le_bytes().to_vec()),
            (1, 0x1015, 4, p(EVENTS)),
            (1, 0x1015, 5, p(AUTOSAVE_VERSION)),
            (1, 0x1016, 6, p(AUTOSAVE_VERSION)),
            (2, 0x1016, 6, 2u32.to_le_bytes().to_vec()),
            (1, 0x1016, 7, p(CORRECT_FILE_SIZE)),
            (2, 0x1016, 7, 1u16.to_le_bytes().to_vec()),
            (
                1,
                0x1007,
                8,
                [0xffff_ffffu32, 0, 0]
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect()
            ),
            (1, 0x1008, 9, 5u32.to_le_bytes().to_vec()),
            (1, 0x1009, 10, 5u32.to_le_bytes().to_vec()),
        ]
    );
}

#[test]
fn a_refused_connection_reports_the_cameras_reason() {
    let mut replies = 12u32.to_le_bytes().to_vec();
    replies.extend_from_slice(&5u32.to_le_bytes());
    replies.extend_from_slice(&0x2019u32.to_le_bytes());
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: Default::default(),
    };
    let error = block_on(connect(camera, &client())).err().unwrap();
    assert!(matches!(error, Error::Refused(0x2019)), "{error}");
}

#[test]
fn a_camera_in_another_state_is_not_imported_from() {
    let mut replies = acknowledgement("X100T");
    replies.extend(ok(1));
    replies.extend(data(2, &events(&[(CAMERA_STATE, 1)])));
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: Default::default(),
    };
    let error = block_on(async {
        let (mut session, _) = connect(camera, &client()).await.unwrap();
        begin_import(&mut session).await.err().unwrap()
    });
    assert!(matches!(error, Error::Protocol(_)), "{error}");
}
