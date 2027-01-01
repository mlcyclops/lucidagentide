// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A part of a file as the body of a reply, read as the client takes it. No thread is held while the client does not
//! read: a paused player can keep its reply open for hours.

use std::io;
use std::io::SeekFrom;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};

use hyper::body::{Body, Bytes, Frame, SizeHint};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use tokio::sync::mpsc;

/// One read of the file.
const PIECE: u64 = 64 * 1024;

/// `len` bytes of the file at `path`, from `from` on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    /// The file.
    pub path: PathBuf,
    /// The first byte.
    pub from: u64,
    /// How many bytes.
    pub len: u64,
}

/// The body that sends a [`Slice`].
#[derive(Debug)]
pub struct Pieces {
    from: mpsc::Receiver<io::Result<Bytes>>,
    left: u64,
}

impl Pieces {
    /// Opens the file and reads the slice from a task of the runtime.
    ///
    /// # Errors
    /// The file cannot be opened or sought.
    pub async fn open(slice: Slice) -> io::Result<Self> {
        let mut file = tokio::fs::File::open(&slice.path).await?;
        file.seek(SeekFrom::Start(slice.from)).await?;
        let (to, from) = mpsc::channel(2);
        let mut left = slice.len;
        tokio::spawn(async move {
            while left > 0 {
                let mut piece = vec![0; usize::try_from(left.min(PIECE)).unwrap_or_default()];
                let read = match file.read(&mut piece).await {
                    // The file got shorter: the reply cannot be what its length says.
                    Ok(0) => Err(io::ErrorKind::UnexpectedEof.into()),
                    Ok(n) => {
                        piece.truncate(n);
                        left = left.saturating_sub(u64::try_from(n).unwrap_or(u64::MAX));
                        Ok(Bytes::from(piece))
                    }
                    Err(e) => Err(e),
                };
                let failed = read.is_err();
                if to.send(read).await.is_err() || failed {
                    return;
                }
            }
        });
        Ok(Self {
            from,
            left: slice.len,
        })
    }
}

impl Body for Pieces {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        if self.left == 0 {
            return Poll::Ready(None);
        }
        self.from.poll_recv(cx).map(|piece| match piece {
            Some(Ok(piece)) => {
                self.left = self
                    .left
                    .saturating_sub(u64::try_from(piece.len()).unwrap_or(u64::MAX));
                Some(Ok(Frame::data(piece)))
            }
            Some(Err(e)) => Some(Err(e)),
            None => Some(Err(io::ErrorKind::UnexpectedEof.into())),
        })
    }

    fn is_end_stream(&self) -> bool {
        self.left == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}
