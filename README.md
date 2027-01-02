<h1 align="center">Fubako</h1>

<p align="center">
  <img src="docs/logo.svg" width="96" alt="Fubako logo">
</p>

<p align="center">
  <a href="https://github.com/samuelba/fubako/actions/workflows/ci.yml"><img src="https://github.com/samuelba/fubako/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/samuelba/fubako/releases/latest"><img src="https://img.shields.io/github/v/release/samuelba/fubako" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/samuelba/fubako" alt="License"></a>
</p>

Fubako (文箱, a lacquered box for letters and documents) is a file manager for Linux, made for
COSMIC, GNOME and KDE on Wayland. Click through the path or type it with completion. Start typing
in a folder, and it shows the matching files of *that* folder instead of searching all of them.

![Fubako's window: places, bookmarks and devices on the left, a folder of files with thumbnails and the sync status of each in the middle, and a preview of the selected photo on the right](docs/screenshots/window.webp)

## Install

```sh
curl -fsSL https://github.com/samuelba/fubako/releases/latest/download/install.sh | sh
```

This installs Fubako for your user, without sudo, to `~/.local/bin/fubako`, with its desktop entry
and icons. It runs on x86_64 and aarch64. With [minisign](https://jedisct1.github.io/minisign/) or
rsign installed, the script also checks the release's signature. To uninstall:

```sh
curl -fsSL https://github.com/samuelba/fubako/releases/latest/download/install.sh | sh -s -- --uninstall
```

Some things need packages that most desktops bring along:

| For | Fedora | Debian and Ubuntu |
|---|---|---|
| The trash, drives, SFTP, WebDAV, opening as root | `gvfs` | `gvfs-backends` |
| Windows shares | `gvfs-smb` | `gvfs-backends` |
| Phones | `gvfs-mtp` | `gvfs-backends` |
| RAR archives | `unar` | `unar` |
| ISO, CAB, RPM and other archives | `7zip` | `7zip` |

### As the default

```sh
fubako default set      # folders open in Fubako
fubako default unset    # and again in what opened them before
```

The switch under **Settings → Default App** does the same. It also answers other programs that
show a file in its folder, such as a browser's downloads, unless another file manager that is
running does so already.

COSMIC always starts its own file manager for that last part. **Stand in for COSMIC Files** puts a
script named `cosmic-files` in `~/.local/bin` that starts Fubako instead. It is off unless you turn
it on, never replaces a file that is there, and needs `~/.local/bin` to come first on the `PATH`.

### File dialogs

**Settings → Default App → Open and save dialogs of other programs** makes Fubako the window in
which others open and save files. It is off unless you turn it on, and counts from your next login
on. Turning it off, `fubako default unset` and uninstalling bring back the dialogs from before.
It was tested with version 1.22 of `xdg-desktop-portal`; old ones may not look for it.

It works for programs that ask the desktop's portal, such as Chrome and everything from Flathub.
Firefox does so with `widget.use-xdg-desktop-portal.file-picker` set to `1` in `about:config`.
Programs that bring their own dialog, as many GTK ones do, go on using it.

### Updates

Once a day, Fubako asks GitHub whether there is a new release, and an hour later again if there was
no answer. When there is one, a notice offers
**Update**, which installs it after checking that it is signed with the release key, then
**Restart**. Turn the daily look off under **Settings → About**.

## What it does

| | |
|---|---|
| **Path** | Breadcrumbs that turn into a text field with Ctrl+L, a click beside them, or by typing `/` or `~`. A click goes on from the folder shown, while Ctrl+L and a double click select the whole path. It completes the names of folders, and with a setting those of files too, knows `~`, `$HOME` and addresses such as `smb://nas/photos`, and Tab accepts. The path of a file opens its folder and selects it. Each folder of the breadcrumbs has a context menu, to open it in a tab, the other pane or a terminal, for example. |
| **Typing** | Shows only the files whose names match, in this folder only. A few letters are enough: `anrp` finds `annual report.pdf`. Enter opens, Esc ends it. A setting jumps from match to match among all files instead. |
| **Search** | Ctrl+F looks through the folder and everything below it, and shows what it finds as it goes. **Search Everywhere** in the menu, or Ctrl+Shift+F, looks through your home folder and then the rest of this computer. |
| **Toolbar** | Buttons for the sidebar, a new tab, a terminal in the folder, the search, the views, a second pane and the preview. Hide those you do not need in the settings under **Toolbar**. In a narrow window, some make room for the path. |
| **Menu** | The button at the end of the toolbar, or F10: make a folder or file, paste, undo, reload, search everywhere, and the settings. |
| **Views** | Icons or a list, tabs, and two panes with F3 or **Open in Other Pane**. Drag tabs to put them in another order. Right-click the header of a list to choose its columns, such as the owner, the permissions or when a file was made. Each folder keeps the look you gave it. |
| **Files** | Copying, moving and deleting run in the background, with progress, and ask what to do when a name is taken. Drop files on a folder, a tab, the sidebar or a part of the path, with Ctrl held down to copy them, which a plus at the pointer tells, or choose a folder with **Copy to…** and **Move to…** in the context menu. Copying, moving, renaming and the trash can be undone. In the trash, a banner restores the selected files or empties it, and **Restore To…** in the context menu puts files into another folder. Select several files and press F2 to rename them all, with a preview of the new names. |
| **Pins** | **Pin to Top** in the context menu puts files and folders before the others in their folder, with a badge. They are shared with Nemo, and stay with a file that is renamed or moved. |
| **Favorites** | **Add to Favorites** marks files and folders with a star, and **Favorites** in the sidebar lists all of them, wherever they are. A search in there looks through them. They are shared with Nemo where that is installed, and follow files that Fubako renames or moves. |
| **Launchers** | Desktop files show the name and icon of their program and start it, once you trust them. The first time, Fubako asks. Those installed for all users are trusted already. |
| **Properties** | Alt+Enter shows size, dates and permissions, calculates the SHA-256 checksum, and sets the program that opens files of this kind. |
| **Preview** | Space shows the selected file: pictures, text with colors, Markdown, music tags, what is in an archive, how large a folder is, and the thumbnails of videos, PDFs and documents. |
| **Programs** | **Run** and **Run in Terminal** in the context menu start files that are marked as executable, and **Open in Editor** shows a script. **Open With → Edit List…** adds and removes the programs for a kind of file or for folders. Drag them into another order; the first is the default. |
| **AppImages** | They show the icon of their program, and opening one that is marked as executable starts it. On disks that mark every file so, such as FAT and NTFS, Fubako asks first, as it does for other programs. |
| **Archives** | Compress to zip, 7z or tar, with a password for the first two. Extract here or to a folder, also RAR, ISO and others if a program for them is installed. |
| **Network** | Windows shares, SFTP, WebDAV and FTP, with the login kept in the keyring if you like. Drives and phones are in the sidebar, with a bar that shows how full they are. |
| **Syncthing** | A badge on each file and folder: up to date, syncing, waiting, failed, paused, ignored or only here. The context menu rescans or pauses a folder. It finds the Syncthing of your user by itself. |
| **Permissions** | A lock marks what you can read but not change among files that are yours to change, and a cross what you cannot even read. |
| **Terminal** | F4 or the button in the toolbar opens yours in the folder: Dropshade, COSMIC Terminal, Ptyxis, GNOME Terminal, Konsole, Ghostty, Kitty, Alacritty, WezTerm or a command of your own. |
| **Root** | **Open as Root** opens the folder in a tab with a warning, after asking for the password. The window itself never runs as root. |
| **Context menu** | Hide the entries you do not need, such as **Open as Root** or **Make Link**, in the settings under **Context Menu**. Their keys still work. |
| **Your own entries** | Add programs to the context menu, for certain kinds of files if you wish. They start without a shell, and commands that hand a file name to one, such as `sh -c {file}`, are refused. |

Bookmarks are shared with Nemo, Nautilus and the file dialogs of GTK. Those for folders that are
under Places anyway, as Nemo makes them, are left in that file but not listed again. Drag
bookmarks to put them in another order. Copy, cut and drag files to and from other programs.
What you copied stays on the clipboard after the window closes. On GNOME that goes for text only,
such as paths, not for files.

![Two panes in the light scheme: icons on the left, a list on the right with the context menu of a document](docs/screenshots/panes.webp)

### Keys

These are the usual ones. You can give a command other keys, or several, in the settings under
**Shortcuts**, also the commands that have none here.

| Key | Does |
|---|---|
| Ctrl+L, `/`, `~` | Type a path |
| Any letter | Show the matching files of this folder |
| Ctrl+F | Search below this folder |
| Ctrl+Shift+F | Search everywhere |
| Space | Preview |
| Alt+← → ↑, Backspace | Back, forward, up |
| Alt+Home | Home |
| Ctrl+T, Ctrl+W, Ctrl+Shift+T | New tab, close it, open it again |
| Ctrl+Tab, Alt+1 … 9 | Go to another tab |
| Ctrl+Enter | Open in a tab |
| F3, F6 | Two panes, go to the other one |
| F5, Ctrl+R | Reload |
| Ctrl+1, Ctrl+2 | Icons, list |
| Ctrl++, Ctrl+−, Ctrl+0 | Larger, smaller, as before |
| Ctrl+H | Hidden files |
| F2 | Rename; with a setting, also a second click on the name of the selected file |
| Del, Shift+Del | Trash, delete for good |
| Ctrl+Z, Ctrl+Y | Undo, redo |
| Ctrl+M | Make a link |
| Ctrl+Shift+C | Copy the path |
| Ctrl+Shift+N | New folder |
| Ctrl+D | Bookmark this folder |
| F4 | Terminal |
| F9 | Sidebar |
| Alt+Enter | Properties |
| Menu, Shift+F10 | Context menu |
| F10 | Main menu |
| Ctrl+, | Settings |

### From a terminal

```sh
fubako                              # your home folder
fubako ~/Downloads smb://nas/photos # each in a tab
fubako --select report.pdf          # selected in its folder
```

## Where things are kept

Settings are in `~/.config/fubako`, the looks of folders and the like in `~/.local/state/fubako`.
Thumbnails go to `~/.cache/thumbnails`, which all file managers share. Fubako sends nothing about
you or your files anywhere: the daily look for updates is the only request it makes by itself.

## Build from source

Install Rust (the stable toolchain) and the development files for xkbcommon, Wayland and GLib
(`libxkbcommon-devel wayland-devel glib2-devel` on Fedora, `libxkbcommon-dev libwayland-dev
libglib2.0-dev` on Debian and Ubuntu), then:

```sh
cargo build --release
./target/release/fubako
```

| Crate | What it holds |
|---|---|
| `fubako` | The window (iced), the command line, settings and desktop integration |
| `fubako-core` | Folders, file operations, undo, search, thumbnails, bookmarks and mounts |
| `fubako-archive` | Reading, extracting and making archives |
| `fubako-sync` | The status of synced files, from Syncthing |
| `fubako-ui` | Design tokens, controls and the pictures of files |
| `fubako-update` | Release checks and signed self-updates |

`cargo test --workspace` runs the tests, all in temporary folders. `FUBAKO_PREVIEW=<folder> cargo
test -p fubako preview` also writes pictures of the window, drawn without a display, to that folder.
Some parts are tested against the real thing, away from your own files and servers:

| Script | Tests |
|---|---|
| `scripts/test-smb.sh` | Windows shares, with a Samba server in a container |
| `scripts/test-syncthing.sh` | Syncthing, with two that know only each other |
| `scripts/test-pins.sh` | Pinned files and favorites, with a GVfs and settings of their own |
| `scripts/test-root.sh` | Changing files as root, in a container |
| `scripts/test-install.sh` | The installer, with made-up releases |
| `scripts/gnome-session.sh` | Runs a command in a GNOME session of its own |

## License

MIT, see [LICENSE](LICENSE). The icons in `assets/icons` are from [Lucide](https://lucide.dev)
(ISC). `THIRD-PARTY.md` in each release lists everything else that is built in.
