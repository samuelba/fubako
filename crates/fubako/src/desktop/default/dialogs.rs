//! Making Fubako the program in which others have files opened and saved.
//!
//! The desktop's portal asks the backend that its `portals.conf` names. The user's own such file
//! comes before that of the system, and may be the only one that is read. So it gets all that the
//! system's says, with Fubako in front for this one thing and what was there before behind it.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::{Folders, MARK, Result, is_ours, quoted, read, remove, value, with, write};
use crate::desktop::portal::NAME;
use crate::storage::store;

const PREFERRED: &str = "[preferred]";
const CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
const FOLDER: &str = "xdg-desktop-portal";
const CONF: &str = "portals.conf";
const US: &str = "fubako";
const PORTAL: &str = "xdg-desktop-portal.service";

/// How the user's file was, and how Fubako left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Changed {
    file: PathBuf,
    before: Option<String>,
    after: String,
}

impl Folders {
    /// The names a file of preferences may have, the first found counting.
    fn conf_names(&self) -> Vec<String> {
        let plain = |name: &&String| {
            let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
            !name.is_empty() && name.chars().all(fits)
        };
        let own = self.desktops.iter().filter(plain);
        own.map(|name| format!("{name}-{CONF}"))
            .chain([CONF.to_owned()])
            .collect()
    }

    /// The user's file that counts, if there is one.
    fn own_conf(&self) -> Option<PathBuf> {
        let folder = self.config.join(FOLDER);
        let files = self.conf_names().into_iter().map(|name| folder.join(name));
        files.into_iter().find(|file| file.is_file())
    }

    /// What the system prefers.
    fn system_conf(&self) -> Result<String> {
        let names = self.conf_names();
        let files = self.portals.iter().flat_map(|folder| {
            let folder = folder.join(FOLDER);
            names.iter().map(move |name| folder.join(name))
        });
        let mut files = files.filter(|file| file.is_file());
        files
            .next()
            .map_or_else(|| Ok(String::new()), |file| read(&file))
    }

    fn portal(&self) -> PathBuf {
        let folder = self.data.join(FOLDER).join("portals");
        folder.join(format!("{US}.portal"))
    }

    fn portal_service(&self) -> PathBuf {
        let folder = self.data.join("dbus-1/services");
        folder.join(format!("{NAME}.service"))
    }

    fn changed(&self) -> PathBuf {
        self.before.with_file_name("dialogs.ron")
    }

    /// Whether files are chosen in Fubako.
    pub fn has_dialogs(&self) -> bool {
        let conf = self.own_conf().and_then(|file| read(&file).ok());
        let first = conf
            .as_deref()
            .and_then(|text| value(text, PREFERRED, CHOOSER));
        first.and_then(super::first) == Some(US)
            && read(&self.portal()).is_ok_and(|text| is_ours(&text))
    }

    /// Has files chosen in Fubako, from the next start of the portal on.
    pub fn take_dialogs(&self) -> Result<()> {
        if self.has_dialogs() {
            return Ok(());
        }
        let program = quoted(&self.program)?;
        let service = format!("{MARK}\n[D-BUS Service]\nName={NAME}\nExec={program} --portal\n");
        let portal = format!("{MARK}\n[portal]\nDBusName={NAME}\nInterfaces={CHOOSER};\n");
        let files = [(self.portal(), portal), (self.portal_service(), service)];
        for (file, _) in &files {
            let old = read(file)?;
            if file.is_symlink() || !(old.is_empty() || is_ours(&old)) {
                return Err(format!(
                    "{} is there already, and not Fubako's",
                    file.display()
                ));
            }
        }
        let own = self.own_conf();
        let mut before = own.as_deref().map(read).transpose()?;
        let text = match &before {
            Some(text) => text.clone(),
            None => self.system_conf()?,
        };
        // Taken once already, and only half of it is left.
        if let Some(earlier) = store::read::<Changed>(&self.changed())
            && own.as_ref() == Some(&earlier.file)
            && before.as_ref() == Some(&earlier.after)
        {
            before = earlier.before;
        }
        let others =
            value(&text, PREFERRED, CHOOSER).or_else(|| value(&text, PREFERRED, "default"));
        let others = others.unwrap_or("*").split(';').map(str::trim);
        let others = others.filter(|name| !matches!(*name, "" | "none" | US));
        let list = listed([US].into_iter().chain(others));
        let first_name = || self.conf_names().swap_remove(0);
        let file = own.unwrap_or_else(|| self.config.join(FOLDER).join(first_name()));
        if file.is_symlink() {
            return Err(format!("{} is a link to another file", file.display()));
        }
        let changed = Changed {
            after: with(&text, PREFERRED, CHOOSER, Some(&list)),
            before,
            file,
        };
        // First, so that there is always a way back.
        store::save(&self.changed(), &changed)?;
        let done = files
            .iter()
            .try_for_each(|(file, text)| write(file, text))
            .and_then(|()| write(&changed.file, &changed.after));
        done.map_err(|error| match self.leave_dialogs() {
            Ok(()) => error,
            Err(more) => format!("{error}, and {more}"),
        })
    }

    /// Has files chosen where they were before. What was changed since by others stays.
    pub fn leave_dialogs(&self) -> Result<()> {
        if let Some(changed) = store::read::<Changed>(&self.changed()) {
            let now = read(&changed.file)?;
            match &changed.before {
                Some(before) if now == changed.after => write(&changed.file, before)?,
                None if now == changed.after => remove(&changed.file)?,
                _ => {}
            }
        }
        if let Some(file) = self.own_conf() {
            let text = read(&file)?;
            let list = value(&text, PREFERRED, CHOOSER).unwrap_or_default();
            let names = list.split(';').map(str::trim);
            if names.clone().any(|name| name == US) {
                let others = names.filter(|name| !matches!(*name, "" | US));
                let others = listed(others);
                let others = Some(others.as_str()).filter(|it| !it.is_empty());
                write(&file, &with(&text, PREFERRED, CHOOSER, others))?;
            }
        }
        for file in [self.portal(), self.portal_service()] {
            if is_ours(&read(&file)?) {
                remove(&file)?;
            }
        }
        remove(&self.changed())
    }
}

/// Has the portal that runs now read again whom to ask. It would go on asking Fubako otherwise,
/// whom the bus cannot start any more, and there would be no dialogs. Blocks.
pub fn restart_portal() {
    if cfg!(test) {
        return;
    }
    let restarted = Command::new("systemctl")
        .args(["--user", "--no-block", "try-restart", PORTAL])
        .stdin(Stdio::null())
        .output();
    match restarted {
        Ok(told) if told.status.success() => {}
        Ok(told) => tracing::info!(?told, "the portal goes on as it is"),
        Err(error) => tracing::info!(%error, "the portal goes on as it is"),
    }
}

fn listed<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names.flat_map(|name| [name, ";"]).collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::super::tests::home;
    use super::*;

    const SYSTEM: &str = "[preferred]\ndefault=cosmic;gtk;\n\
                          org.freedesktop.impl.portal.Secret=oo7-portal;\n";

    fn cosmic(folder: &Path) -> Folders {
        let home = home(folder, "cosmic");
        let file = home.portals[0].join("xdg-desktop-portal/cosmic-portals.conf");
        write(&file, SYSTEM).unwrap();
        home
    }

    fn conf(home: &Folders, name: &str) -> PathBuf {
        home.config.join("xdg-desktop-portal").join(name)
    }

    #[test]
    fn it_comes_first_and_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let home = cosmic(folder.path());
        assert!(!home.has_dialogs());
        for _ in 0..2 {
            home.take_dialogs().unwrap();
            assert!(home.has_dialogs());
        }
        let file = conf(&home, "cosmic-portals.conf");
        let text = read(&file).unwrap();
        assert_eq!(value(&text, PREFERRED, "default"), Some("cosmic;gtk;"));
        assert!(text.contains("Secret=oo7-portal;"));
        assert_eq!(value(&text, PREFERRED, CHOOSER), Some("fubako;cosmic;gtk;"));
        let service = read(&home.portal_service()).unwrap();
        assert!(service.contains("\nExec='/home/me/my apps/fubako' --portal\n"));

        home.unset().unwrap();
        assert!(!home.has_dialogs());
        for file in [file, home.portal(), home.portal_service(), home.changed()] {
            assert!(!file.exists(), "{}", file.display());
        }
        home.leave_dialogs().unwrap();
    }

    #[test]
    fn taking_the_rest_again_still_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let home = cosmic(folder.path());
        home.take_dialogs().unwrap();
        remove(&home.portal()).unwrap();
        assert!(!home.has_dialogs());
        home.take_dialogs().unwrap();
        assert!(home.has_dialogs());
        home.leave_dialogs().unwrap();
        assert!(!conf(&home, "cosmic-portals.conf").exists());
    }

    #[test]
    fn a_file_of_the_user_comes_back_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let home = cosmic(folder.path());
        let file = conf(&home, "portals.conf");
        let mine = format!("# mine\n[preferred]\n{CHOOSER}=kde\n");
        write(&file, &mine).unwrap();
        home.take_dialogs().unwrap();
        assert!(home.has_dialogs());
        assert!(!conf(&home, "cosmic-portals.conf").exists());
        let taken = read(&file).unwrap();
        assert_eq!(taken, mine.replace("=kde", "=fubako;kde;"));
        home.leave_dialogs().unwrap();
        assert_eq!(read(&file).unwrap(), mine);

        home.take_dialogs().unwrap();
        write(&file, &format!("{taken}default=gnome\n")).unwrap();
        home.leave_dialogs().unwrap();
        let later = mine.replace("=kde", "=kde;") + "default=gnome\n";
        assert_eq!(read(&file).unwrap(), later, "what was added stays");
    }

    #[test]
    fn what_is_not_ours_is_not_touched() {
        let folder = tempfile::tempdir().unwrap();
        let home = cosmic(folder.path());
        write(&home.portal(), "[portal]\nDBusName=other\n").unwrap();
        assert!(home.take_dialogs().is_err());
        home.leave_dialogs().unwrap();
        assert!(read(&home.portal()).unwrap().contains("other"));
        assert!(!home.config.exists());
    }

    #[test]
    fn odd_names_of_desktops_lead_nowhere() {
        let folder = tempfile::tempdir().unwrap();
        let mut home = home(folder.path(), "../../x");
        home.desktops.push("gnome".into());
        assert_eq!(home.conf_names(), ["gnome-portals.conf", "portals.conf"]);
        home.take_dialogs().unwrap();
        let text = read(&conf(&home, "gnome-portals.conf")).unwrap();
        assert_eq!(text, format!("[preferred]\n{CHOOSER}=fubako;*;\n"));
    }
}
