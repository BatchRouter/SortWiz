<p align="center"><img src=".github/wiz-mark.svg" width="96" height="96" alt=""></p>
<h1 align="center">SortWiz</h1>
<p align="center">Sort a folder full of files into folders by what is in them.</p>

## Install

SortWiz has been used on Linux and has sorted a small folder on Windows. On macOS only the automatic tests have run. Try it on a copy of a folder first.

Linux and macOS, in a terminal:

```sh
curl -fsSL https://github.com/BatchRouter/SortWiz/releases/latest/download/install.sh | sh
```

Windows, in PowerShell:

```powershell
irm https://github.com/BatchRouter/SortWiz/releases/latest/download/install.ps1 | iex
```

Both commands install SortWiz for your account only, and need no administrator rights. They compare the download with the release's SHA-256 list. Read [install.sh](https://github.com/BatchRouter/SortWiz/releases/latest/download/install.sh) and [install.ps1](https://github.com/BatchRouter/SortWiz/releases/latest/download/install.ps1) first if you like. SortWiz is then in your Start menu or app menu.

[View the SortWiz website](https://batchrouter.github.io/SortWiz/) · [Read the manual](https://batchrouter.github.io/DocWiz/sortwiz/)

### Downloads

| System | Installer | Without installing |
| --- | --- | --- |
| Every system, with [ExeWiz](https://batchrouter.github.io/ExeWiz/) | [SortWiz-Setup.ewz](https://github.com/BatchRouter/SortWiz/releases/latest/download/SortWiz-Setup.ewz) |  |
| Windows x64 | [Setup](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-windows-x64-setup.exe) | [ZIP](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-windows-x64.zip) |
| Windows ARM64 | [Setup](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-windows-arm64-setup.exe) | [ZIP](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-windows-arm64.zip) |
| macOS 11 or later | [Disk image](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-macos-universal.dmg), [Package](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-macos-universal.pkg) | [Apple silicon](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-macos-apple-silicon.tar.gz), [Intel](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-macos-intel.tar.gz) |
| Linux x64 | [DEB](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-linux-x64.deb), [RPM](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-linux-x64.rpm) | [AppImage](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-linux-x64.AppImage), [tar.gz](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-linux-x64.tar.gz) |
| Linux ARM64 | [DEB](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-linux-arm64.deb), [RPM](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-linux-arm64.rpm) | [AppImage](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-linux-arm64.AppImage), [tar.gz](https://github.com/BatchRouter/SortWiz/releases/latest/download/sortwiz-linux-arm64.tar.gz) |

Compare a file with [SHA256SUMS](https://github.com/BatchRouter/SortWiz/releases/latest/download/SHA256SUMS) before you open it. The programs are not signed by Microsoft or Apple, so Windows SmartScreen and macOS can warn about a file you downloaded with a browser. On Linux you need glibc 2.35 or later and OpenGL, and `curl` for the online services.

## Quick start

![SortWiz with a folder of mixed files and the folders they would go to](site/assets/sort.png)

1. Drop a folder on the window, or choose one.
2. Look at the preview. It shows every file with its new folder and name. Nothing has moved yet.
3. Pick another way to sort for photos, music, films or any other kind on the left. The preview follows.
4. Choose the button at the bottom to start.

To go back, open History and choose "Put the files back". If a selected folder or its parent now leads elsewhere or a subfolder links outside the sorted folders, restore the original folder and try again. Older runs did not record where links led. If a folder was deliberately reached through a link, check its original location and restore the files manually.

## Features

In builds with DesignWiz 0.9 or later, settings groups have borders by default. To hide them in SortWiz and other compatible Wiz apps, turn off **Show settings borders** in [ShellWiz](https://batchrouter.github.io/ShellWiz/) under **Themes**.

### What it reads

| Kind | Sorted by | Where that comes from |
| --- | --- | --- |
| Photos and videos | Year, month, day, event, country, town, camera | EXIF and video data, the place in the photo, names such as `IMG_20240712_153012.jpg` |
| Screenshots | Year and month | Their names, in several languages |
| Music | Artist, album, track, year | The tags in the file, or a name such as `Robyn - Honey.mp3` |
| Series and films | Series, season, episode, film year | The file name |
| Documents | Type such as invoice or contract, author, year | The text and data in PDF, Word, Excel, PowerPoint and OpenDocument files |
| Books, archives, programs and everything else | Author or type of file | The file itself and its name |

Files that belong together stay together. A photo keeps its RAW and `.xmp` file, a film keeps its subtitles, and a Live Photo keeps its video.

Towns and countries come from a list inside the program, so a photo's place is never sent anywhere.

### Folders and names

Each kind has a few ways to sort. To write your own, open the pencil next to it. This one makes folders such as `Photos/2024/Midsummer`:

```text
Photos/{year}/{event|date}
```

A word in braces is a fact about the file, and `|` means "or else". Square brackets leave out a part when the fact is not known, as in `{track} {title}[ ({year})]`. [All words and rules](docs/patterns.md)

You can also give files with certain words a folder of their own, for example everything with "Hemnet" in its name or title to `Documents/House`.

### Copy or move

SortWiz can sort inside the folder, or copy or move everything to another one. Between two disks it copies with the engine of [CopyWiz](https://github.com/BatchRouter/CopyWiz), compares the copy with the original, and removes the original only then. A file with tags or access rights that would get lost on the way stays where it is.

It does not replace files. If a name is taken, the new file gets a number. Files with the same content go to a folder called Duplicates, or stay where they are if you prefer. SortWiz never deletes one.

### Undo

Every run is written down before the first file moves. History lists the runs and puts files back where they were. If the computer stops in the middle, SortWiz tells you at the next start and you can put back what was moved. A file that you changed after sorting stays where it is. If a disk is not connected, you can try again later.

### Online services

All of these are off until you turn them on in Settings. They get the artist and title, the name of the series or film, or the fingerprint of a song. Your files are not uploaded.

| Service | Finds | Needs |
| --- | --- | --- |
| [MusicBrainz](https://musicbrainz.org) | The album and year of a song | |
| [AcoustID](https://acoustid.org) | What a song without a name is, by its sound | A free key |
| [TVmaze](https://www.tvmaze.com) | The titles of episodes | |
| [TMDB](https://www.themoviedb.org) | The right title and year of a film | A free key |

AcoustID asks for a key of your own from 1 January 2027. This product uses the TMDB API but is not endorsed or certified by TMDB.

### Keyboard

| Key | What it does |
| --- | --- |
| Ctrl+O | Choose a folder |
| F5 | Read the folder again |
| Esc | Go back to the files |

You can also start it with a folder: `sortwiz ~/Downloads`.

## Build from source

You need a current stable Rust, 1.92 or later.

```sh
cargo build --release
```

The program is `target/release/sortwiz` (`sortwiz.exe` on Windows). On Debian and Ubuntu, first install the packages for desktop programs:

```sh
sudo apt-get install build-essential pkg-config libxkbcommon-dev libwayland-dev libx11-dev \
  libxcursor-dev libxi-dev libxrandr-dev libgl1-mesa-dev libegl-dev
```

Before you send a change, run:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

To see changes in the window while you write them, use [live mode](https://github.com/BatchRouter/CoreWiz/blob/dev/AI/instructions/live.md) from CoreWiz.

## The Wiz family

[StartWiz](https://batchrouter.github.io/StartWiz/) lists the Wiz tools. [StoreWiz](https://batchrouter.github.io/StoreWiz/) installs several in one go. The window's design comes from [DesignWiz](https://batchrouter.github.io/DesignWiz/). [BatchRouter](https://batchrouter.com) makes them.

## License

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). Each download includes the licenses of the libraries it uses.
