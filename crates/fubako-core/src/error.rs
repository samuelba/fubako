//! What goes wrong with files, in words to show.

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("It does not exist")]
    NotFound,
    #[error("You do not have permission")]
    Denied,
    #[error("It is not a folder")]
    NotFolder,
    /// The server or device must be connected first.
    #[error("It is not connected")]
    NotMounted,
    /// GVfs has no backend for this kind of address.
    #[error("Support for {0}:// is not installed. It is in the package {package}", package = package(.0))]
    Unsupported(String),
    #[error("Something with that name already exists")]
    Exists,
    #[error("The disk is full")]
    NoSpace,
    /// It cannot be removed as long as programs have files on it open.
    #[error("A program is still using it")]
    Busy,
    #[error("Cancelled")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

/// The packages of Fedora, and of Debian and Ubuntu, with what `scheme` needs.
fn package(scheme: &str) -> &'static str {
    match scheme {
        "smb" => "gvfs-smb or gvfs-backends",
        "nfs" => "gvfs-nfs or gvfs-backends",
        "mtp" => "gvfs-mtp or gvfs-backends",
        "afc" => "gvfs-afc or gvfs-backends",
        "gphoto2" => "gvfs-gphoto2 or gvfs-backends",
        _ => "gvfs or gvfs-backends",
    }
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        use std::io::ErrorKind;
        match error.kind() {
            ErrorKind::NotFound => Self::NotFound,
            ErrorKind::PermissionDenied => Self::Denied,
            ErrorKind::NotADirectory => Self::NotFolder,
            ErrorKind::AlreadyExists => Self::Exists,
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::NoSpace,
            _ => Self::Other(error.to_string()),
        }
    }
}

impl From<glib::Error> for Error {
    fn from(error: glib::Error) -> Self {
        match error.kind::<gio::IOErrorEnum>() {
            Some(gio::IOErrorEnum::NotFound) => Self::NotFound,
            Some(gio::IOErrorEnum::PermissionDenied) => Self::Denied,
            Some(gio::IOErrorEnum::NotDirectory) => Self::NotFolder,
            Some(gio::IOErrorEnum::NotMounted) => Self::NotMounted,
            Some(gio::IOErrorEnum::Exists) => Self::Exists,
            Some(gio::IOErrorEnum::NoSpace) => Self::NoSpace,
            Some(gio::IOErrorEnum::Busy) => Self::Busy,
            Some(gio::IOErrorEnum::Cancelled) => Self::Cancelled,
            _ => Self::Other(error.message().to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_of_errors_mean_the_same() {
        let missing = std::fs::read("/nonexistent/x").unwrap_err();
        assert_eq!(Error::from(missing), Error::NotFound);
        let missing = glib::Error::new(gio::IOErrorEnum::NotFound, "x");
        assert_eq!(Error::from(missing), Error::NotFound);
        let odd = glib::Error::new(gio::IOErrorEnum::Failed, "the server said no");
        assert_eq!(Error::from(odd).to_string(), "the server said no");
    }
}
