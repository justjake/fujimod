//! ImportImage enters the gallery. A selected transfer needs its own first
//! event, so never try it as a fallback after gallery negotiation.
use fujimod_fuji_wireless::{
    Client, Error, Photo, connect_camera_remote, gallery, import::Destination,
};
use futures_lite::io::{AsyncRead, AsyncWrite};
use std::time::Duration;

const MAX_BYTES: usize = 128 * 1024 * 1024;

#[derive(Default)]
struct Original(Vec<u8>);

impl Destination for Original {
    fn saved(&self, _: &str, _: &Photo) -> bool {
        false
    }

    async fn resume(&mut self, _: &str, photo: &Photo) -> Result<u32, Error> {
        if !(1..=MAX_BYTES).contains(&(photo.size as usize)) {
            return Err(Error::Destination("invalid original size".into()));
        }
        self.0.clear();
        Ok(0)
    }

    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
        if offset as usize != self.0.len() || bytes.len() > MAX_BYTES - self.0.len() {
            return Err(Error::Destination("invalid original chunk".into()));
        }
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    async fn complete(&mut self, _: &str, photo: &Photo) -> Result<(), Error> {
        if self.0.len() != photo.size as usize {
            return Err(Error::Destination("incomplete original".into()));
        }
        Ok(())
    }
}

pub(super) async fn download<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    local: [u8; 4],
) -> Result<Vec<u8>, String> {
    let client =
        Client::camera_remote("FUJIMOD", local.into()).map_err(|_| "invalid PTP client")?;
    eprintln!("PTP opening session");
    let (mut session, camera) = connect_camera_remote(stream, &client)
        .await
        .map_err(|_| "PTP connection failed")?;
    let result: Result<_, &str> = async {
        eprintln!("PTP opening gallery");
        let gallery = gallery::open_detected(&mut session, 4096, 64, Duration::ZERO)
            .await
            .map_err(|_| "PTP gallery negotiation failed")?
            .gallery;
        let handle = *gallery.handles.first().ok_or("PTP gallery empty")?;
        eprintln!("PTP downloading original");
        let mut original = Original::default();
        gallery::download_original(
            &mut session,
            gallery.profile,
            handle,
            &camera.name,
            &mut original,
            |_| true,
        )
        .await
        .map_err(|_| "PTP original download failed")?;
        Ok(original.0)
    }
    .await;
    eprintln!("PTP closing session");
    let close = session.close().await;
    let bytes = result?;
    close.map_err(|_| "PTP session close failed")?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_contiguous_original() {
        futures_lite::future::block_on(async {
            let mut original = Original::default();
            let mut photo = Photo {
                filename: String::new(),
                capture_date: String::new(),
                size: MAX_BYTES as u32 + 1,
            };
            assert!(original.resume("", &photo).await.is_err());
            photo.size = 3;
            assert_eq!(original.resume("", &photo).await.unwrap(), 0);
            original.write(0, &[1, 2]).await.unwrap();
            assert!(original.write(1, &[3]).await.is_err());
            assert!(original.complete("", &photo).await.is_err());
            original.write(2, &[3]).await.unwrap();
            original.complete("", &photo).await.unwrap();
            assert_eq!(original.0, [1, 2, 3]);
        });
    }
}
