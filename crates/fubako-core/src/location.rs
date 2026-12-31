//! Where a file or folder is: a local path, or a GVfs URI such as `smb://nas/photos`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use gio::prelude::*;
use percent_encoding::{AsciiSet, CONTROLS, percent_decode, percent_encode};

/// What GLib escapes in the path of a URI.
const PATH: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b';')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// The same for one name in it.
const NAME: &AsciiSet = &PATH.add(b'/');

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Location {
    Local(PathBuf),
    /// A URI that is not `file://`, without a trailing slash unless it is a root.
    Remote(String),
}

/// What follows `scheme://`, without a password, and with escapes for what would end the path.
fn tidied(scheme: &str, rest: &str) -> String {
    let (server, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let mut tidy = match server.rsplit_once('@') {
        Some((user, host)) => {
            let user = user.split_once(':').map_or(user, |(user, _)| user);
            format!("{user}@{host}")
        }
        None => server.to_owned(),
    };
    let web = matches!(scheme, "http" | "https");
    for (at, letter) in path.char_indices() {
        let code = path.as_bytes().get(at + 1..at + 3);
        let escaped = code.is_some_and(|code| code.iter().all(u8::is_ascii_hexdigit));
        match letter {
            '#' if !web => tidy.push_str("%23"),
            '?' if !web => tidy.push_str("%3F"),
            '%' if !escaped => tidy.push_str("%25"),
            letter => tidy.push(letter),
        }
    }
    tidy
}

/// Keeps what GVfs knows of the server, or the share, that `uri` is on. It would free that with
/// the last file there, even if another thread is just making one, and crash.
fn keep_known(uri: &str) {
    static KNOWN: LazyLock<Mutex<HashMap<String, gio::File>>> = LazyLock::new(Mutex::default);
    // `smb:`, nothing and the server; GVfs tells the shares of a server apart.
    let length = if uri.starts_with("smb://") { 4 } else { 3 };
    let top: String = uri.split_inclusive('/').take(length).collect();
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    known
        .entry(top)
        .or_insert_with_key(|top| gio::File::for_uri(top));
}

impl Location {
    /// A local path, made absolute against the working directory, without `.` and `..`.
    pub fn local(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let absolute = if path.is_absolute() {
            path.to_owned()
        } else {
            std::env::current_dir().unwrap_or_default().join(path)
        };
        Self::Local(normalized(&absolute))
    }

    /// Reads a URI; `None` for text that is not one, or a `file://` URI of another host. A
    /// password in it is left out.
    pub fn from_uri(uri: &str) -> Option<Self> {
        let (scheme, rest) = uri.split_once("://")?;
        let valid = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if !valid {
            return None;
        }
        if !scheme.eq_ignore_ascii_case("file") {
            let scheme = scheme.to_ascii_lowercase();
            let rest = tidied(&scheme, rest);
            let trimmed = rest.trim_end_matches('/');
            let root = !trimmed.contains('/');
            return Some(Self::Remote(match (root, trimmed.is_empty()) {
                (_, true) => format!("{scheme}:///"),
                (true, false) => format!("{scheme}://{trimmed}/"),
                (false, false) => format!("{scheme}://{trimmed}"),
            }));
        }
        let path = &rest[rest.find('/')?..];
        let host = &rest[..rest.len() - path.len()];
        if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
            return None;
        }
        let bytes: Vec<u8> = percent_decode(path.as_bytes()).collect();
        Some(Self::local(PathBuf::from(OsString::from_vec(bytes))))
    }

    pub fn of_file(file: &gio::File) -> Self {
        // GVfs gives remote files a path in its FUSE mount, so only native ones are local.
        if let Some(path) = file.path().filter(|_| file.is_native()) {
            return Self::local(path);
        }
        let uri = file.uri();
        Self::from_uri(&uri).unwrap_or_else(|| Self::Remote(uri.into()))
    }

    pub fn file(&self) -> gio::File {
        match self {
            Self::Local(path) => gio::File::for_path(path),
            Self::Remote(uri) => {
                keep_known(uri);
                gio::File::for_uri(uri)
            }
        }
    }

    pub fn uri(&self) -> String {
        match self {
            Self::Local(path) => {
                format!(
                    "file://{}",
                    percent_encode(path.as_os_str().as_bytes(), PATH)
                )
            }
            Self::Remote(uri) => uri.clone(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Local(path) => Some(path),
            Self::Remote(_) => None,
        }
    }

    /// A path other programs can open: the path itself, or the one in GVfs's FUSE mount.
    pub fn reachable_path(&self) -> Option<PathBuf> {
        match self {
            Self::Local(path) => Some(path.clone()),
            // A program of the user is not to change files with the rights of root unnoticed.
            Self::Remote(_) if self.scheme() == "admin" => None,
            Self::Remote(_) => self.file().path(),
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }

    /// `smb` of `smb://nas/photos`, `file` of a local path.
    pub fn scheme(&self) -> &str {
        match self {
            Self::Local(_) => "file",
            Self::Remote(uri) => uri.split("://").next().unwrap_or_default(),
        }
    }

    /// The server it is on, as the address calls it.
    pub fn host(&self) -> Option<String> {
        if self.is_local() {
            return None;
        }
        let uri = self.uri();
        let (_, rest) = uri.split_once("://")?;
        let server = rest.split('/').next()?;
        let host = server.rsplit_once('@').map_or(server, |(_, host)| host);
        (!host.is_empty()).then(|| host.to_owned())
    }

    pub fn is_trash(&self) -> bool {
        self.scheme() == "trash"
    }

    /// The list of [favorites](crate::favorites).
    pub fn is_favorites(&self) -> bool {
        self.scheme() == "favorites"
    }

    /// It only shows what is elsewhere.
    pub fn is_listing(&self) -> bool {
        matches!(
            self.scheme(),
            "favorites" | "recent" | "network" | "computer"
        )
    }

    #[must_use]
    pub fn join(&self, name: impl AsRef<std::ffi::OsStr>) -> Self {
        let name = name.as_ref();
        match self {
            Self::Local(path) => Self::Local(path.join(name)),
            Self::Remote(uri) => Self::Remote(format!(
                "{}/{}",
                uri.trim_end_matches('/'),
                percent_encode(name.as_bytes(), NAME)
            )),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::Local(path) => path.parent().map(|parent| Self::Local(parent.to_owned())),
            Self::Remote(uri) => {
                let (scheme, rest) = uri.split_once("://")?;
                let rest = rest.trim_end_matches('/');
                match rest.rsplit_once('/') {
                    Some((parent, _)) => Self::from_uri(&format!("{scheme}://{parent}")),
                    None if !rest.is_empty() && matches!(scheme, "trash" | "recent") => {
                        Some(Self::Remote(format!("{scheme}:///")))
                    }
                    None => None,
                }
            }
        }
    }

    /// The last part of the name, as bytes the file system uses. `None` if a server has a name
    /// that would lead elsewhere on this computer.
    pub fn file_name(&self) -> Option<OsString> {
        match self {
            Self::Local(path) => path.file_name().map(ToOwned::to_owned),
            Self::Remote(uri) => {
                let (_, rest) = uri.split_once("://")?;
                let (_, last) = rest.trim_end_matches('/').rsplit_once('/')?;
                let name: Vec<u8> = percent_decode(last.as_bytes()).collect();
                let leads = name.iter().any(|byte| matches!(byte, b'/' | 0));
                let possible = !leads && name != b"." && name != b"..";
                possible.then(|| OsString::from_vec(name))
            }
        }
    }

    /// A short name for tabs and titles.
    pub fn label(&self) -> String {
        if let Some(name) = self.file_name() {
            return crate::entry::plain(&name.to_string_lossy()).into_owned();
        }
        match self {
            Self::Local(_) => "/".to_owned(),
            Self::Remote(uri) => {
                let (scheme, rest) = uri.split_once("://").unwrap_or((uri, ""));
                let host = rest.trim_matches('/');
                let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
                match (scheme, host.is_empty()) {
                    ("trash", true) => "Trash".to_owned(),
                    ("recent", true) => "Recent".to_owned(),
                    ("favorites", true) => "Favorites".to_owned(),
                    ("network", true) => "Network".to_owned(),
                    ("admin", true) => "/ (as root)".to_owned(),
                    (_, true) => scheme.to_owned(),
                    (_, false) => host.to_owned(),
                }
            }
        }
    }

    /// What the path bar shows as text: a path, or a readable URI.
    pub fn display(&self) -> String {
        match self {
            Self::Local(path) => path.to_string_lossy().into_owned(),
            Self::Remote(uri) => {
                match std::str::from_utf8(&percent_decode(uri.as_bytes()).collect::<Vec<u8>>()) {
                    // A `%`, `#` or `?` in a name must stay escaped, or the text names another file.
                    Ok(decoded) if !decoded.contains(['%', '#', '?']) => decoded.to_owned(),
                    _ => uri.clone(),
                }
            }
        }
    }

    /// True for `self` inside `folder`, at any depth, and for `folder` itself.
    pub fn is_within(&self, folder: &Self) -> bool {
        match (self, folder) {
            (Self::Local(path), Self::Local(folder)) => path.starts_with(folder),
            (Self::Remote(uri), Self::Remote(folder)) => {
                let folder = folder.trim_end_matches('/');
                uri.trim_end_matches('/') == folder
                    || uri
                        .strip_prefix(folder)
                        .is_some_and(|rest| rest.starts_with('/'))
            }
            _ => false,
        }
    }

    /// This location and those above it, from the root down.
    pub fn ancestry(&self) -> Vec<Self> {
        let mut chain = vec![self.clone()];
        while let Some(parent) = chain.last().and_then(Self::parent) {
            chain.push(parent);
        }
        chain.reverse();
        chain
    }
}

fn normalized(path: &Path) -> PathBuf {
    let mut clean = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::ParentDir => {
                clean.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri(text: &str) -> Location {
        Location::from_uri(text).unwrap()
    }

    #[test]
    fn a_remote_name_cannot_lead_elsewhere() {
        assert_eq!(uri("smb://h/s/a%20b").file_name(), Some("a b".into()));
        for name in ["..%2F..%2Fa", "%2E%2E", "a%00"] {
            assert_eq!(
                uri(&format!("smb://h/s/{name}")).file_name(),
                None,
                "{name}"
            );
        }
    }

    #[test]
    fn a_password_is_left_out() {
        assert_eq!(uri("sftp://me:s3@cret@h/a").uri(), "sftp://me@h/a");
        assert_eq!(uri("smb://D;me:secret@h").uri(), "smb://D;me@h/");
        assert_eq!(uri("smb://me@h:445/a:b@c").uri(), "smb://me@h:445/a:b@c");
    }

    #[test]
    fn a_name_is_not_cut_at_a_number_sign() {
        let odd = uri("smb://nas/C#/what?/100%/a%20b%2");
        assert_eq!(odd.uri(), "smb://nas/C%23/what%3F/100%25/a%20b%252");
        assert_eq!(uri(&odd.uri()), odd);
        assert_eq!(uri("https://h/a?b=1#c").uri(), "https://h/a?b=1#c");
    }

    /// GVfs crashes here unless what it knows of the share is kept.
    #[test]
    fn many_threads_use_the_same_share() {
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let photo = uri("smb://nas/photos/a.jpg");
                    for _ in 0..20_000 {
                        assert_eq!(photo.file().uri(), "smb://nas/photos/a.jpg");
                    }
                });
            }
        });
    }

    #[test]
    fn local_paths_survive_the_way_through_a_uri() {
        for path in [
            "/",
            "/home/me/a b",
            "/tmp/100%",
            "/tmp/ünï/#1?.txt",
            "/tmp/[x]",
        ] {
            let location = Location::local(path);
            assert_eq!(uri(&location.uri()), location, "{path}");
        }
        let odd = Location::Local(PathBuf::from(OsString::from_vec(b"/tmp/\xff\xfe".to_vec())));
        assert_eq!(odd.uri(), "file:///tmp/%FF%FE");
        assert_eq!(uri(&odd.uri()), odd);
    }

    #[test]
    fn our_uris_are_the_ones_glib_makes() {
        for path in [
            "/tmp/a b",
            "/tmp/ü&=+,;:@$!*'()~",
            "/tmp/[a]{b}^`|\\\"<>#?%",
        ] {
            let location = Location::local(path);
            assert_eq!(location.uri(), location.file().uri(), "{path}");
        }
    }

    #[test]
    fn paths_are_made_clean() {
        assert_eq!(
            Location::local("/a/./b/../c//d/"),
            Location::Local("/a/c/d".into())
        );
        assert_eq!(Location::local("/.."), Location::Local("/".into()));
    }

    #[test]
    fn only_uris_are_read_as_uris() {
        assert_eq!(Location::from_uri("/home/me"), None);
        assert_eq!(Location::from_uri("not a://uri"), None);
        assert_eq!(Location::from_uri("file://other-host/x"), None);
        assert_eq!(uri("FILE://localhost/etc"), Location::local("/etc"));
        assert_eq!(
            uri("SMB://nas/Photos/"),
            Location::Remote("smb://nas/Photos".into())
        );
        assert_eq!(uri("smb://nas"), uri("smb://nas/"));
        assert_eq!(uri("trash://"), uri("trash:///"));
    }

    #[test]
    fn remote_locations_have_parents_and_names() {
        let photo = uri("smb://nas/photos/2026/a%20b.jpg");
        assert_eq!(photo.file_name().unwrap(), "a b.jpg");
        assert_eq!(photo.parent().unwrap(), uri("smb://nas/photos/2026"));
        assert_eq!(uri("smb://nas/photos").parent().unwrap(), uri("smb://nas/"));
        assert_eq!(uri("smb://nas/").parent(), None);
        assert_eq!(uri("trash:///x").parent().unwrap(), uri("trash:///"));
        assert_eq!(uri("trash:///").parent(), None);
    }

    #[test]
    fn joined_names_are_escaped() {
        assert_eq!(
            uri("smb://nas/").join("a/b #1"),
            Location::Remote("smb://nas/a%2Fb%20%231".into())
        );
        assert_eq!(Location::local("/a").join("b c"), Location::local("/a/b c"));
    }

    #[test]
    fn labels_are_short() {
        assert_eq!(Location::local("/home/me").label(), "me");
        assert_eq!(Location::local("/").label(), "/");
        assert_eq!(uri("smb://me@nas/").label(), "nas");
        assert_eq!(uri("trash:///").label(), "Trash");
    }

    #[test]
    fn text_shows_readable_uris_that_still_name_the_same_file() {
        assert_eq!(uri("smb://nas/a%20b").display(), "smb://nas/a b");
        assert_eq!(uri("smb://nas/50%25").display(), "smb://nas/50%25");
    }

    #[test]
    fn within_compares_whole_names() {
        let folder = Location::local("/a/b");
        assert!(Location::local("/a/b/c").is_within(&folder));
        assert!(folder.is_within(&folder));
        assert!(!Location::local("/a/bc").is_within(&folder));
        assert!(uri("smb://nas/a/b").is_within(&uri("smb://nas/a")));
        assert!(uri("smb://nas/a").is_within(&uri("smb://nas/")));
        assert!(!uri("smb://nas/ab").is_within(&uri("smb://nas/a")));
        assert!(!folder.is_within(&uri("smb://nas/")));
    }

    #[test]
    fn ancestry_runs_from_the_root() {
        let labels: Vec<_> = Location::local("/a/b")
            .ancestry()
            .iter()
            .map(Location::label)
            .collect();
        assert_eq!(labels, ["/", "a", "b"]);
    }

    #[test]
    fn servers_go_by_their_name() {
        let host = |uri: &str| Location::from_uri(uri).unwrap().host();
        assert_eq!(host("smb://me@nas/x/y"), Some("nas".to_owned()));
        assert_eq!(host("sftp://nas:2222/"), Some("nas:2222".to_owned()));
        assert_eq!(host("trash:///"), None);
        assert_eq!(Location::local("/etc").host(), None);
    }
}
