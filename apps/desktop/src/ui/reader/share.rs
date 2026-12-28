use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::{
    ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager},
    Foundation::TypedEventHandler,
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference},
    Win32::{Foundation::HWND, UI::Shell::IDataTransferManagerInterop},
    core::{HSTRING, factory},
};

pub(super) struct PageShare {
    manager: DataTransferManager,
    token: i64,
}

impl Drop for PageShare {
    fn drop(&mut self) {
        let _ = self.manager.RemoveDataRequested(self.token);
    }
}

pub(super) async fn bitmap(bytes: &[u8]) -> anyhow::Result<RandomAccessStreamReference> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(bytes)?;
    let buffer = writer.DetachBuffer()?;
    let stream = InMemoryRandomAccessStream::new()?;
    let written = stream.WriteAsync(&buffer)?.await?;
    anyhow::ensure!(written as usize == bytes.len(), "Incomplete image");
    stream.Seek(0)?;
    Ok(RandomAccessStreamReference::CreateFromStream(&stream)?)
}

pub(super) fn show(
    w: &Window,
    bitmap: RandomAccessStreamReference,
    page: usize,
) -> anyhow::Result<PageShare> {
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w)
        .map_err(|_| anyhow::anyhow!("Missing window"))?
        .as_raw()
    else {
        anyhow::bail!("Missing Windows handle");
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
    let requested = std::sync::atomic::AtomicBool::new(false);
    let handler =
        TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
            let request = args.ok()?.Request()?;
            if requested.swap(true, std::sync::atomic::Ordering::Relaxed) {
                return request.FailWithDisplayText(&HSTRING::from("Choose Share image again."));
            }
            let data = request.Data()?;
            data.Properties()?
                .SetTitle(&HSTRING::from(format!("Page {page}")))?;
            data.SetBitmap(&bitmap)
        });
    let token = manager.DataRequested(&handler)?;
    let guard = PageShare { manager, token };
    unsafe {
        interop.ShowShareUIForWindow(hwnd)?;
    }
    Ok(guard)
}
