use super::{ACCEPTED, ACTIVATE, LIMIT, OPEN, TIMEOUT, gallery, invalid, parse};
use async_channel::{Receiver, Sender};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        io::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const PROC_PIDPATHINFO_MAXSIZE: u32 = 4096;

unsafe extern "C" {
    fn proc_pidpath(pid: libc::c_int, buffer: *mut libc::c_void, buffersize: u32) -> libc::c_int;
}

pub struct Primary {
    incoming: Receiver<Option<String>>,
    wake: OwnedFd,
    listener: Option<JoinHandle<()>>,
    socket: PathBuf,
    _lock: File,
}

impl Primary {
    pub fn incoming(&self) -> Receiver<Option<String>> {
        self.incoming.clone()
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        self.incoming.close();
        let byte = [1u8];
        unsafe {
            libc::write(self.wake.as_raw_fd(), byte.as_ptr().cast(), 1);
        }
        if let Some(thread) = self.listener.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.socket);
    }
}

fn endpoints(root: &Path) -> io::Result<(PathBuf, PathBuf)> {
    fs::create_dir_all(root)?;
    let meta = fs::metadata(root)?;
    let mut hasher = Sha256::new();
    hasher.update(unsafe { libc::geteuid() }.to_le_bytes());
    hasher.update(meta.dev().to_le_bytes());
    hasher.update(meta.ino().to_le_bytes());
    let digest = hasher.finalize();
    let mut tag = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut tag, "{byte:02x}");
    }
    let sock_name = format!("koma-{tag}.sock");
    let lock_name = format!("koma-{tag}.lock");
    let base = std::env::temp_dir();
    let dir = if base.join(&sock_name).as_os_str().len() < 100 {
        base
    } else {
        PathBuf::from("/tmp")
    };
    Ok((dir.join(lock_name), dir.join(sock_name)))
}

fn try_lock(path: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(file));
    }
    let err = io::Error::last_os_error();
    if err.kind() == ErrorKind::WouldBlock {
        Ok(None)
    } else {
        Err(err)
    }
}

fn pid_path(pid: libc::pid_t) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; PROC_PIDPATHINFO_MAXSIZE as usize];
    let len = unsafe { proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    buf.truncate(len as usize);
    Ok(buf)
}

fn verify_peer(fd: RawFd) -> io::Result<()> {
    let mut cred: libc::xucred = unsafe { std::mem::zeroed() };
    let mut cred_len = size_of::<libc::xucred>() as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERCRED,
            (&raw mut cred).cast(),
            &mut cred_len,
        )
    } != 0
        || cred.cr_version != libc::XUCRED_VERSION
        || cred.cr_uid != unsafe { libc::geteuid() }
    {
        return Err(ErrorKind::PermissionDenied.into());
    }
    let mut pid: libc::pid_t = 0;
    let mut pid_len = size_of::<libc::pid_t>() as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &mut pid_len,
        )
    } != 0
        || pid <= 0
    {
        return Err(ErrorKind::PermissionDenied.into());
    }
    let ours = pid_path(unsafe { libc::getpid() })?;
    let theirs = pid_path(pid)?;
    if ours != theirs {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn send(stream: &mut UnixStream, link: Option<&str>) -> io::Result<()> {
    let timeout = Duration::from_millis(TIMEOUT.into());
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    verify_peer(stream.as_raw_fd())?;
    let mut payload = Vec::with_capacity(link.map_or(1, |s| s.len() + 1));
    if let Some(link) = link {
        payload.push(OPEN);
        payload.extend_from_slice(link.as_bytes());
    } else {
        payload.push(ACTIVATE);
    }
    let len = u16::try_from(payload.len()).map_err(|_| invalid())?;
    stream.write_all(&len.to_be_bytes())?;
    stream.write_all(&payload)?;
    stream.flush()?;
    let mut ack = [0u8; 1];
    stream.read_exact(&mut ack)?;
    if ack != [ACCEPTED] {
        return Err(ErrorKind::ConnectionRefused.into());
    }
    Ok(())
}

fn receive(stream: &mut UnixStream, queue: &Sender<Option<String>>) -> io::Result<()> {
    let timeout = Duration::from_millis(TIMEOUT.into());
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    verify_peer(stream.as_raw_fd())?;
    let mut header = [0u8; 2];
    stream.read_exact(&mut header)?;
    let len = usize::from(u16::from_be_bytes(header));
    if len == 0 || len > LIMIT + 1 {
        return Err(invalid());
    }
    let mut data = vec![0u8; len];
    stream.read_exact(&mut data)?;
    let request = match data.as_slice() {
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
    stream.write_all(&[ACCEPTED])?;
    stream.flush()?;
    Ok(())
}

fn wake_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as libc::c_int; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let read = unsafe { OwnedFd::from_raw_fd(fds[0]) };
    let write = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    for fd in [read.as_raw_fd(), write.as_raw_fd()] {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags >= 0 {
            unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        }
        let cloexec = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if cloexec >= 0 {
            unsafe { libc::fcntl(fd, libc::F_SETFD, cloexec | libc::FD_CLOEXEC) };
        }
    }
    Ok((read, write))
}

fn listen(listener: UnixListener, wake: OwnedFd, queue: Sender<Option<String>>) {
    let mut fds = [
        libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        fds[0].revents = 0;
        fds[1].revents = 0;
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if ready < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if fds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            break;
        }
        if fds[0].revents & libc::POLLIN != 0 {
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = receive(&mut stream, &queue);
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return,
                }
            }
        }
    }
}

pub fn launch(
    root: &Path,
    args: impl IntoIterator<Item = OsString>,
) -> io::Result<Option<Primary>> {
    let link = parse(args)?;
    let (lock_path, sock_path) = endpoints(root)?;
    let deadline = Instant::now() + Duration::from_millis(TIMEOUT.into());
    loop {
        if let Some(lock) = try_lock(&lock_path)? {
            let _ = fs::remove_file(&sock_path);
            let listener = UnixListener::bind(&sock_path)?;
            let _ = fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600));
            listener.set_nonblocking(true)?;
            let (wake_read, wake_write) = wake_pipe()?;
            let (queue, incoming) = async_channel::bounded(32);
            if link.is_some() {
                queue
                    .try_send(link)
                    .map_err(|_| io::Error::from(ErrorKind::BrokenPipe))?;
            }
            let handle = thread::Builder::new()
                .name("Koma activation".into())
                .spawn(move || listen(listener, wake_read, queue))?;
            return Ok(Some(Primary {
                incoming,
                wake: wake_write,
                listener: Some(handle),
                socket: sock_path,
                _lock: lock,
            }));
        }
        match UnixStream::connect(&sock_path) {
            Ok(mut stream) => {
                send(&mut stream, link.as_deref())?;
                return Ok(None);
            }
            Err(err)
                if matches!(
                    err.kind(),
                    ErrorKind::NotFound
                        | ErrorKind::ConnectionRefused
                        | ErrorKind::Interrupted
                        | ErrorKind::WouldBlock
                ) && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err),
        }
    }
}
