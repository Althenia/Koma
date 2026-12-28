use async_channel::{Receiver, Sender};
use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{self, ErrorKind},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_NO_DATA,
        ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE,
        INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        EqualSid, GetTokenInformation, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_FIRST_PIPE_INSTANCE,
        FILE_FLAG_OVERLAPPED, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FileIdInfo,
        GetFileInformationByHandleEx, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
        SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
            GetNamedPipeServerProcessId, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_MESSAGE, WaitNamedPipeW,
        },
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{
            CreateEventW, GetCurrentProcess, GetCurrentProcessId, INFINITE, OpenProcess,
            OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
        },
    },
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

const LIMIT: usize = 2048;
const TIMEOUT: u32 = 5000;
const ACTIVATE: u8 = 1;
const OPEN: u8 = 2;
const ACCEPTED: u8 = 3;

pub struct Primary {
    incoming: Receiver<Option<String>>,
    stop: Arc<OwnedHandle>,
    listener: Option<JoinHandle<()>>,
    _pipe: Arc<OwnedHandle>,
}

impl Primary {
    pub fn incoming(&self) -> Receiver<Option<String>> {
        self.incoming.clone()
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        self.incoming.close();
        unsafe {
            SetEvent(self.stop.as_raw_handle());
        }
        if let Some(thread) = self.listener.take() {
            let _ = thread.join();
        }
    }
}

fn invalid() -> io::Error {
    ErrorKind::InvalidInput.into()
}

fn gallery(raw: &str) -> io::Result<String> {
    if raw.is_empty() || raw.len() > LIMIT || raw.chars().any(char::is_control) {
        return Err(invalid());
    }
    koma_provider::gallery_link(raw, None).map_err(|_| invalid())
}

const SCHEME: &str = "koma-gallery://";

fn shared(raw: &str) -> io::Result<String> {
    let address = raw.strip_prefix(SCHEME).ok_or_else(invalid)?;
    if address.len() > LIMIT
        || address
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '?' | '#' | '"' | '\\' | '@' | '%'))
    {
        return Err(invalid());
    }
    let url = format!("https://{address}");
    if gallery(&url)? != url {
        return Err(invalid());
    }
    Ok(url)
}

pub fn open_address(raw: &str) -> io::Result<String> {
    let raw = raw.trim();
    if raw.starts_with(SCHEME) {
        shared(raw)
    } else {
        gallery(raw)
    }
}

pub fn share_address(url: &str) -> io::Result<String> {
    let url = gallery(url)?;
    let address = url.strip_prefix("https://").ok_or_else(invalid)?;
    let encoded = format!("{SCHEME}{address}");
    shared(&encoded)?;
    Ok(encoded)
}

fn parse(args: impl IntoIterator<Item = OsString>) -> io::Result<Option<String>> {
    let mut args = args.into_iter();
    let Some(arg) = args.next() else {
        return Ok(None);
    };
    let arg = arg.to_str().ok_or_else(invalid)?;
    let link = if arg == "--open-shared" {
        let value = args.next().ok_or_else(invalid)?;
        shared(value.to_str().ok_or_else(invalid)?)?
    } else if matches!(arg, "-g" | "--gallery") {
        let value = args.next().ok_or_else(invalid)?;
        gallery(value.to_str().ok_or_else(invalid)?)?
    } else {
        gallery(arg.strip_prefix("--gallery=").ok_or_else(invalid)?)?
    };
    if args.next().is_some() {
        return Err(invalid());
    }
    Ok(Some(link))
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn event() -> io::Result<OwnedHandle> {
    owned(unsafe { CreateEventW(null(), 1, 0, null()) })
}

fn endpoint(root: &Path) -> io::Result<Vec<u16>> {
    fs::create_dir_all(root)?;
    let directory = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(root)?;
    let mut id = FILE_ID_INFO::default();
    check(unsafe {
        GetFileInformationByHandleEx(
            directory.as_raw_handle(),
            FileIdInfo,
            (&raw mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    })?;
    let serial = id.VolumeSerialNumber;
    let index = u128::from_le_bytes(id.FileId.Identifier);
    Ok(
        format!(r"\\.\pipe\Althenia.Koma.{serial:016x}.{index:032x}")
            .encode_utf16()
            .chain([0])
            .collect(),
    )
}

#[derive(Default)]
#[repr(C)]
struct User {
    token: TOKEN_USER,
    sid: [u32; SECURITY_MAX_SID_SIZE as usize / 4],
}

impl User {
    fn load(&mut self, process: HANDLE) -> io::Result<()> {
        let mut token = null_mut();
        check(unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) })?;
        let token = owned(token)?;
        let mut len = 0;
        check(unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                (&raw mut *self).cast(),
                size_of::<Self>() as u32,
                &mut len,
            )
        })
    }
}

fn image(process: HANDLE) -> io::Result<Vec<u16>> {
    let mut path = vec![0; 32768];
    let mut len = path.len() as u32;
    check(unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len)
    })?;
    path.truncate(len as usize);
    Ok(path)
}

fn session(pid: u32) -> io::Result<u32> {
    let mut session = 0;
    check(unsafe { ProcessIdToSessionId(pid, &mut session) })?;
    Ok(session)
}

fn peer(
    pipe: HANDLE,
    lookup: unsafe extern "system" fn(HANDLE, *mut u32) -> i32,
) -> io::Result<(OwnedHandle, u32)> {
    let mut pid = 0;
    check(unsafe { lookup(pipe, &mut pid) })?;
    let remote = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let current = unsafe { GetCurrentProcess() };
    let mut ours = User::default();
    let mut theirs = User::default();
    ours.load(current)?;
    theirs.load(remote.as_raw_handle())?;
    if unsafe { EqualSid(ours.token.User.Sid, theirs.token.User.Sid) } == 0
        || session(pid)? != session(unsafe { GetCurrentProcessId() })?
        || image(current)? != image(remote.as_raw_handle())?
    {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok((remote, pid))
}

struct Connection<'a> {
    pipe: &'a OwnedHandle,
    stop: &'a OwnedHandle,
}

impl Connection<'_> {
    fn transfer(
        &self,
        timeout: u32,
        begin: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> io::Result<usize> {
        let pipe = self.pipe.as_raw_handle();
        let done = event()?;
        let mut op = OVERLAPPED {
            hEvent: done.as_raw_handle(),
            ..Default::default()
        };
        let mut n = 0;
        let operation = &raw mut op;
        if begin(pipe, operation) == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(err);
            }
            let events = [self.stop.as_raw_handle(), done.as_raw_handle()];
            let result = unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, timeout) };
            if result != WAIT_OBJECT_0 + 1 {
                unsafe {
                    CancelIoEx(pipe, operation);
                    GetOverlappedResult(pipe, operation, &mut n, 1);
                }
                return Err(if result == WAIT_TIMEOUT {
                    ErrorKind::TimedOut
                } else {
                    ErrorKind::Interrupted
                }
                .into());
            }
        }
        check(unsafe { GetOverlappedResult(pipe, operation, &mut n, 1) })?;
        Ok(n as usize)
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        let sent = self.transfer(TIMEOUT, |pipe, op| unsafe {
            WriteFile(pipe, data.as_ptr(), data.len() as u32, null_mut(), op)
        })?;
        if sent != data.len() {
            return Err(ErrorKind::WriteZero.into());
        }
        Ok(())
    }

    fn read(&self, data: &mut [u8]) -> io::Result<usize> {
        self.transfer(TIMEOUT, |pipe, op| unsafe {
            ReadFile(pipe, data.as_mut_ptr(), data.len() as u32, null_mut(), op)
        })
    }

    fn send(&self, link: Option<&str>) -> io::Result<()> {
        let (_peer, pid) = peer(self.pipe.as_raw_handle(), GetNamedPipeServerProcessId)?;
        unsafe {
            AllowSetForegroundWindow(pid);
        }
        if let Some(link) = link {
            let mut message = vec![OPEN];
            message.extend_from_slice(link.as_bytes());
            self.write(&message)?;
        } else {
            self.write(&[ACTIVATE])?;
        }
        let mut ack = [0];
        if self.read(&mut ack)? != 1 || ack != [ACCEPTED] {
            return Err(ErrorKind::ConnectionRefused.into());
        }
        Ok(())
    }

    fn receive(&self, queue: &Sender<Option<String>>) -> io::Result<()> {
        let _peer = peer(self.pipe.as_raw_handle(), GetNamedPipeClientProcessId)?;
        let mut data = [0; LIMIT + 1];
        let n = self.read(&mut data)?;
        let request = match &data[..n] {
            [ACTIVATE] => None,
            [OPEN, raw @ ..] => {
                let raw = std::str::from_utf8(raw).map_err(|_| invalid())?;
                let link = gallery(raw)?;
                if raw != link {
                    return Err(invalid());
                }
                Some(link)
            }
            _ => return Err(invalid()),
        };
        queue
            .try_send(request)
            .map_err(|_| io::Error::from(ErrorKind::WouldBlock))?;
        self.write(&[ACCEPTED])?;
        let _ = self.read(&mut [0]);
        Ok(())
    }

    fn listen(&self, queue: Sender<Option<String>>) {
        while unsafe { WaitForSingleObject(self.stop.as_raw_handle(), 0) } == WAIT_TIMEOUT {
            match self.transfer(INFINITE, |pipe, op| unsafe { ConnectNamedPipe(pipe, op) }) {
                Ok(_) => (),
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) => (),
                Err(e) if e.raw_os_error() == Some(ERROR_NO_DATA as i32) => {
                    unsafe {
                        DisconnectNamedPipe(self.pipe.as_raw_handle());
                    }
                    continue;
                }
                Err(_) => break,
            }
            let _ = self.receive(&queue);
            unsafe {
                DisconnectNamedPipe(self.pipe.as_raw_handle());
            }
        }
    }
}

pub fn launch(
    root: &Path,
    args: impl IntoIterator<Item = OsString>,
) -> io::Result<Option<Primary>> {
    let link = parse(args)?;
    let name = endpoint(root)?;
    let stop = Arc::new(event()?);
    let deadline = Instant::now() + Duration::from_millis(TIMEOUT.into());
    loop {
        let pipe = owned(unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64,
                (LIMIT + 1) as u32,
                TIMEOUT,
                null(),
            )
        });
        match pipe {
            Ok(pipe) => {
                let pipe = Arc::new(pipe);
                let (queue, incoming) = async_channel::bounded(32);
                if link.is_some() {
                    queue
                        .try_send(link)
                        .map_err(|_| io::Error::from(ErrorKind::BrokenPipe))?;
                }
                let server = pipe.clone();
                let shutdown = stop.clone();
                let listener = thread::Builder::new()
                    .name("Koma activation".into())
                    .spawn(move || {
                        Connection {
                            pipe: &server,
                            stop: &shutdown,
                        }
                        .listen(queue)
                    })?;
                return Ok(Some(Primary {
                    incoming,
                    stop,
                    listener: Some(listener),
                    _pipe: pipe,
                }));
            }
            Err(err)
                if matches!(
                    err.raw_os_error().map(|n| n as u32),
                    Some(ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY)
                ) => {}
            Err(err) => return Err(err),
        }
        let client = owned(unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        });
        match client {
            Ok(pipe) => {
                Connection {
                    pipe: &pipe,
                    stop: &stop,
                }
                .send(link.as_deref())?;
                return Ok(None);
            }
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                let remaining = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u32;
                if remaining == 0 {
                    return Err(ErrorKind::TimedOut.into());
                }
                if let Err(err) = check(unsafe { WaitNamedPipeW(name.as_ptr(), remaining) })
                    && err.raw_os_error() != Some(ERROR_FILE_NOT_FOUND as i32)
                {
                    return Err(err);
                }
            }
            Err(err)
                if err.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32)
                    && Instant::now() < deadline =>
            {
                continue;
            }
            Err(err) => return Err(err),
        }
    }
}
