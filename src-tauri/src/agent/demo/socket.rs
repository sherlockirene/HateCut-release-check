//! Local to this uid and checkout. No TCP listener, discovery broadcast or
//! ability to pass a project, executable or path as part of the request.
use super::{Failure, Outcome};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    net::Shutdown,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    time::Duration,
};

const VERSION: &str = concat!("podcast-demo/1/", env!("CARGO_PKG_VERSION"));
const LIMIT: usize = 160;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    protocol: String,
    // None is a read-only probe. Only a matching mounted view can run a demo.
    session: Option<String>,
}

// SAFETY: geteuid does not dereference pointers and has no preconditions.
fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn verify_peer(stream: &UnixStream) -> io::Result<()> {
    let (mut user, mut group) = (0, 0);
    // SAFETY: the borrowed socket and both output pointers live through the call.
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) };
    if result != 0 || uid() != user {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn directory() -> PathBuf {
    let digest = Sha256::digest(env!("CARGO_MANIFEST_DIR").as_bytes());
    let key = u64::from_be_bytes(digest[..8].try_into().unwrap());
    PathBuf::from(format!("/private/tmp/podcast-live-{}-{key:016x}", uid()))
}

fn check_dir(dir: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != uid() || meta.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(super) struct Server {
    _lease: File,
    pub listener: UnixListener,
}

impl Server {
    pub fn bind() -> io::Result<Self> {
        Self::bind_at(&directory())
    }

    fn bind_at(dir: &Path) -> io::Result<Self> {
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(dir)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        check_dir(dir)?;
        let lease = File::options()
            .create(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(dir.join("instance"))?;
        lease.try_lock()?;
        let path = dir.join("control");
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_socket() || meta.uid() != uid() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::remove_file(&path)?;
        }
        Ok(Self {
            _lease: lease,
            listener: UnixListener::bind(path)?,
        })
    }
}

pub(super) fn serve(
    mut stream: UnixStream,
    handle: impl FnOnce(Option<String>) -> Outcome,
) -> io::Result<()> {
    verify_peer(&stream)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut bytes = vec![];
    (&mut stream)
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    let response = match serde_json::from_slice::<Request>(&bytes) {
        Ok(r) if bytes.len() <= LIMIT && r.protocol == VERSION => handle(r.session),
        _ => Err(Failure::Invalid),
    };
    serde_json::to_writer(stream, &response)?;
    Ok(())
}

pub(super) fn call(session: Option<String>) -> Outcome {
    exchange(&directory(), session).unwrap_or(Err(Failure::Offline))
}

fn exchange(dir: &Path, session: Option<String>) -> io::Result<Outcome> {
    check_dir(dir)?;
    let stream = UnixStream::connect(dir.join("control"))?;
    verify_peer(&stream)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.set_read_timeout(Some(Duration::from_secs(if session.is_some() {
        110
    } else {
        2
    })))?;
    serde_json::to_writer(
        &stream,
        &Request {
            protocol: VERSION.into(),
            session,
        },
    )?;
    stream.shutdown(Shutdown::Write)?;
    let mut bytes = Vec::new();
    stream.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes).unwrap_or(Err(Failure::Invalid)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn only_local_private_owner_and_one_listener() {
        let dir = tempfile::tempdir_in("/private/tmp").unwrap();
        let path = dir.path().join("server");
        let server = Server::bind_at(&path).unwrap();
        assert!(Server::bind_at(&path).is_err());
        let caller = path.clone();
        let thread = std::thread::spawn(move || exchange(&caller, None).unwrap().unwrap());
        serve(server.listener.accept().unwrap().0, |request| {
            assert_eq!(request, None);
            Ok("view-1".to_string())
        })
        .unwrap();
        assert_eq!(thread.join().unwrap(), "view-1");
        drop(server);
        let fresh = Server::bind_at(&path).unwrap();
        drop(fresh);
        let alias = dir.path().join("alias");
        symlink(&path, &alias).unwrap();
        assert!(Server::bind_at(&alias).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Server::bind_at(&path).is_err());
    }

    #[test]
    fn path_commands_stale_protocol_and_oversize_cannot_run() {
        for bytes in [
            serde_json::json!({"protocol":VERSION, "path":"/tmp/example"}).to_string(),
            serde_json::json!({"protocol":VERSION, "op":"seek","session":"abc"}).to_string(),
            serde_json::json!({"protocol":"wrong", "session":"abc"}).to_string(),
            "x".repeat(200),
        ] {
            let (server, mut client) = UnixStream::pair().unwrap();
            client.write_all(bytes.as_bytes()).unwrap();
            client.shutdown(Shutdown::Write).unwrap();
            serve(server, |_| panic!("invalid request reached the editor")).unwrap();
            assert_eq!(
                serde_json::from_reader::<_, Outcome>(client).unwrap(),
                Err(Failure::Invalid)
            );
        }
    }
}
