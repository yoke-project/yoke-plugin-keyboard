//! Hyprland's two sockets: requests on `.socket.sock`, one per connection, and the event lines of
//! `.socket2.sock`.
//!
//! **A Yoke unit is launched with no environment beyond its own**, so `HYPRLAND_INSTANCE_SIGNATURE` is
//! not there: the instance is looked for under `$XDG_RUNTIME_DIR/hypr`, or `/run/user/<uid>/hypr` where
//! that is not set either. An instance counts when its lock names a process that runs and its request
//! socket exists; of several, the one whose lock is newest. A signature given to the Plugin (`--instance`)
//! is used as it is.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;

/// The longest a request waits for Hyprland's answer.
pub const REQUEST_WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HyprError {
    /// No running instance of Hyprland was found.
    NotFound(String),
    /// The instance was found and its socket failed.
    Io(String),
}

impl fmt::Display for HyprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HyprError::NotFound(m) | HyprError::Io(m) => f.write_str(m),
        }
    }
}

/// What the Plugin asks Hyprland. Behind a trait, so that a test stands in for it.
#[async_trait]
pub trait Hyprland: Send + Sync + 'static {
    /// One request, as `hyprctl` sends it (`j/vdstatus`), and Hyprland's whole answer.
    async fn request(&self, command: &str) -> Result<String, HyprError>;
}

/// The account's runtime directory.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0);
    PathBuf::from(format!("/run/user/{uid}"))
}

fn running(pid: &str) -> bool {
    !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) && Path::new("/proc").join(pid).exists()
}

/// The directory of the Hyprland instance to talk to.
pub fn locate(runtime: &Path, signature: Option<&str>) -> Result<PathBuf, HyprError> {
    let hypr = runtime.join("hypr");
    if let Some(signature) = signature {
        let dir = hypr.join(signature);
        return if dir.join(".socket.sock").exists() {
            Ok(dir)
        } else {
            Err(HyprError::NotFound(format!("no Hyprland instance {signature} under {}", hypr.display())))
        };
    }
    let entries = std::fs::read_dir(&hypr)
        .map_err(|_| HyprError::NotFound(format!("Hyprland is not running: no {}", hypr.display())))?;
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let dir = entry.path();
        let lock = dir.join("hyprland.lock");
        let Ok(text) = std::fs::read_to_string(&lock) else { continue };
        if !running(text.lines().next().unwrap_or("").trim()) || !dir.join(".socket.sock").exists() {
            continue;
        }
        let at = std::fs::metadata(&lock).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        if newest.as_ref().map_or(true, |(t, _)| at > *t) {
            newest = Some((at, dir));
        }
    }
    newest
        .map(|(_, dir)| dir)
        .ok_or_else(|| HyprError::NotFound(format!("Hyprland is not running: no live instance under {}", hypr.display())))
}

/// An instance's sockets.
pub struct Socket {
    pub dir: PathBuf,
}

#[async_trait]
impl Hyprland for Socket {
    async fn request(&self, command: &str) -> Result<String, HyprError> {
        let path = self.dir.join(".socket.sock");
        let exchange = async {
            let mut stream = UnixStream::connect(&path).await?;
            stream.write_all(command.as_bytes()).await?;
            let mut answer = String::new();
            stream.read_to_string(&mut answer).await?;
            Ok::<_, std::io::Error>(answer)
        };
        match tokio::time::timeout(REQUEST_WAIT, exchange).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(e)) => Err(HyprError::Io(format!("{}: {e}", path.display()))),
            Err(_) => Err(HyprError::Io(format!("{}: no answer within {:?}", path.display(), REQUEST_WAIT))),
        }
    }
}

impl Socket {
    /// The event lines, one per event, until Hyprland goes away.
    pub async fn events(&self) -> Result<Lines<BufReader<UnixStream>>, HyprError> {
        let path = self.dir.join(".socket2.sock");
        let stream = UnixStream::connect(&path).await.map_err(|e| HyprError::Io(format!("{}: {e}", path.display())))?;
        Ok(BufReader::new(stream).lines())
    }
}

/// An event line of Hyprland, `<name>>><data>`: its name and its data.
pub fn event(line: &str) -> Option<(&str, &str)> {
    line.split_once(">>")
}

/// A string as a Lua literal: quoted, with what would end or escape it escaped.
pub fn lua_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_event_lines() {
        assert_eq!(event("monitoradded>>DP-5"), Some(("monitoradded", "DP-5")));
        assert_eq!(event("garbage"), None);
    }

    #[test]
    fn quotes_lua_strings() {
        assert_eq!(lua_string("DP-5"), "\"DP-5\"");
        assert_eq!(lua_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
    }
}
