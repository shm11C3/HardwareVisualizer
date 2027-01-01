//! Linux side of [`crate::platform::process_executable::app_icons`].
//!
//! A Linux executable carries no icon. The desktop entry of an app names the
//! command that starts it and its icon, so the entry is searched by executable.
//! A Flatpak app is not found: its entry names `flatpak`, and its executable has a
//! path that is valid only in its sandbox.
//! <https://specifications.freedesktop.org/desktop-entry-spec/latest/>

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::platform::process_executable::AppIcon;

/// Folders in which each app has a folder of its own.
const APP_ROOTS: [&str; 4] = ["/opt", "/usr/lib", "/usr/lib64", "/usr/share"];
/// The sizes of an app's own icon, the best for a small square first.
const ICON_FOLDERS: [&str; 8] = [
  "icons/hicolor/48x48/apps",
  "icons/hicolor/64x64/apps",
  "icons/hicolor/scalable/apps",
  "icons/hicolor/128x128/apps",
  "icons/hicolor/256x256/apps",
  "icons/hicolor/512x512/apps",
  "icons/hicolor/32x32/apps",
  "pixmaps",
];

pub(crate) fn icons(executables: HashSet<PathBuf>) -> HashMap<PathBuf, AppIcon> {
  let commands = env::var_os("PATH").unwrap_or_default();
  let commands: Vec<PathBuf> = env::split_paths(&commands).collect();
  icons_in(executables, &data_folders(), &commands)
}

/// Where apps install their desktop entries and icons, the user's own first.
fn data_folders() -> Vec<PathBuf> {
  let shared = env::var_os("XDG_DATA_DIRS").filter(|folders| !folders.is_empty());
  let shared = shared.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
  let own = dirs::data_dir().into_iter();
  own.chain(env::split_paths(&shared)).collect()
}

fn icons_in(
  executables: HashSet<PathBuf>,
  data: &[PathBuf],
  commands: &[PathBuf],
) -> HashMap<PathBuf, AppIcon> {
  let launchers = launchers(data, commands);
  let icons = executables.into_iter().filter_map(|executable| {
    let matches = launchers.iter().filter_map(|launcher| {
      let closeness = launcher.closeness(&executable)?;
      // The plain start of a suite, not that of one of its parts.
      Some(((closeness, Reverse(launcher.arguments)), launcher))
    });
    let (_, launcher) = matches.max_by_key(|(rank, _)| *rank)?;
    let icon = read(&icon_file(&launcher.icon, data)?)?;
    Some((executable, icon))
  });
  icons.collect()
}

/// How sure it is that an executable belongs to an app, the surest last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Closeness {
  /// In the folder that the app has for itself.
  SameFolder,
  /// The command is a script or a link that starts a program of the same name.
  SameName,
  SameFile,
}

/// What a desktop entry says about its app.
struct Launcher {
  /// As the entry has it, without its folder.
  name: String,
  /// Behind all links.
  file: Option<PathBuf>,
  arguments: usize,
  icon: String,
}

impl Launcher {
  fn closeness(&self, executable: &Path) -> Option<Closeness> {
    let file = self.file.as_deref();
    if file == Some(executable) {
      return Some(Closeness::SameFile);
    }
    if executable.file_name() == Some(OsStr::new(&self.name)) {
      return Some(Closeness::SameName);
    }
    let folder = file?.parent()?;
    let is_own = APP_ROOTS
      .iter()
      .any(|root| folder != Path::new(root) && folder.starts_with(root));
    (is_own && executable.parent() == Some(folder)).then_some(Closeness::SameFolder)
  }
}

fn launchers(data: &[PathBuf], commands: &[PathBuf]) -> Vec<Launcher> {
  let folders = data.iter().map(|folder| folder.join("applications"));
  let mut files: Vec<PathBuf> = folders
    .filter_map(|folder| fs::read_dir(folder).ok())
    .flat_map(|files| files.flatten().map(|file| file.path()))
    .filter(|file| file.extension().is_some_and(|kind| kind == "desktop"))
    .collect();
  // The same answer whatever order the file system has.
  files.sort();
  let launcher = |file: PathBuf| launcher(&fs::read_to_string(file).ok()?, commands);
  files.into_iter().filter_map(launcher).collect()
}

fn launcher(entry: &str, commands: &[PathBuf]) -> Option<Launcher> {
  let main = entry
    .lines()
    .skip_while(|line| line.trim() != "[Desktop Entry]")
    .skip(1)
    .take_while(|line| !line.starts_with('['));
  let (mut command, mut icon) = (None, None);
  for (key, value) in main.filter_map(|line| line.split_once('=')) {
    match key.trim() {
      "Exec" => command = Some(value.trim()),
      "Icon" => icon = Some(value.trim()),
      _ => {}
    }
  }
  let (program, arguments) = program(command?)?;
  let program = Path::new(&program);
  let file = if program.is_absolute() {
    program.canonicalize().ok()
  } else {
    let mut files = commands.iter().map(|folder| folder.join(program));
    files.find_map(|file| file.canonicalize().ok())
  };
  Some(Launcher {
    name: program.file_name()?.to_str()?.to_owned(),
    file,
    arguments,
    icon: icon.filter(|icon| !icon.is_empty())?.to_owned(),
  })
}

/// The program that a command starts and the number of its options. `None` for an
/// interpreter or a launcher such as `python3 /usr/share/app/main.py`: every other
/// script it runs would get the icon.
fn program(command: &str) -> Option<(String, usize)> {
  let mut words = words(command).into_iter().peekable();
  words.next_if(|word| word == "env" || word.ends_with("/env"));
  while words.next_if(|word| word.contains('=')).is_some() {}
  let program = words.next()?;
  // `%u` and the like stand for the files to open.
  let arguments: Vec<String> = words.filter(|word| !word.starts_with('%')).collect();
  let only_options = arguments.iter().all(|word| word.starts_with('-'));
  only_options.then_some((program, arguments.len()))
}

/// Splits at spaces outside of double quotes.
fn words(command: &str) -> Vec<String> {
  let mut words = vec![String::new()];
  let mut is_quoted = false;
  for letter in command.chars() {
    match letter {
      '"' => is_quoted = !is_quoted,
      ' ' if !is_quoted => words.push(String::new()),
      _ => words.last_mut().expect("never empty").push(letter),
    }
  }
  words.retain(|word| !word.is_empty());
  words
}

fn icon_file(icon: &str, data: &[PathBuf]) -> Option<PathBuf> {
  if Path::new(icon).is_absolute() {
    return Some(icon.into());
  }
  let folders = ICON_FOLDERS
    .iter()
    .flat_map(|folder| data.iter().map(move |data| data.join(folder)));
  let mut files = folders
    .flat_map(|folder| ["png", "svg"].map(|kind| folder.join(format!("{icon}.{kind}"))));
  files.find(|file| file.is_file())
}

fn read(file: &Path) -> Option<AppIcon> {
  let content = || fs::read(file).ok();
  match file.extension()?.to_str()? {
    "png" => content().map(AppIcon::Png),
    "svg" => content().map(AppIcon::Svg),
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A data folder with the entries `(file name, Exec, Icon)`.
  fn data(entries: &[(&str, &str, &str)], icons: &[&str]) -> tempfile::TempDir {
    let data = tempfile::tempdir().unwrap();
    fs::create_dir_all(data.path().join("applications")).unwrap();
    for (name, exec, icon) in entries {
      let entry = format!(
        "[Desktop Entry]\nType=Application\nExec={exec}\nIcon={icon}\n\n\
         [Desktop Action new]\nExec=other\nIcon=other\n"
      );
      fs::write(data.path().join("applications").join(name), entry).unwrap();
    }
    for icon in icons {
      let file = data.path().join("icons/hicolor").join(icon);
      fs::create_dir_all(file.parent().unwrap()).unwrap();
      fs::write(file, icon).unwrap();
    }
    data
  }

  fn icon_of(executable: &str, data: &tempfile::TempDir) -> Option<String> {
    let executable = PathBuf::from(executable);
    let asked = HashSet::from([executable.clone()]);
    let found = icons_in(asked, &[data.path().into()], &[]).remove(&executable);
    found.map(|icon| match icon {
      AppIcon::Png(content) | AppIcon::Svg(content) => {
        String::from_utf8(content).unwrap()
      }
      AppIcon::Pixels(_) => unreachable!("Linux has only files"),
    })
  }

  #[test]
  fn finds_the_icon_of_a_program_by_the_name_of_its_command() {
    let data = data(
      &[
        ("browser.desktop", "/usr/bin/browser %u", "browser"),
        (
          "mail.desktop",
          "env HINT=/a.desktop /snap/bin/mail %u",
          "org.mail",
        ),
      ],
      &[
        "scalable/apps/browser.svg",
        "48x48/apps/browser.png",
        "scalable/apps/org.mail.svg",
      ],
    );
    let icon = |path| icon_of(path, &data);
    let browser = Some("48x48/apps/browser.png".to_owned());
    assert_eq!(icon("/usr/lib/browser/browser"), browser);
    let mail = Some("scalable/apps/org.mail.svg".to_owned());
    assert_eq!(icon("/snap/mail/7/usr/lib/mail/mail"), mail);
    assert_eq!(icon("/usr/bin/other"), None);
  }

  #[test]
  fn an_interpreter_does_not_get_the_icon_of_a_script() {
    let data = data(
      &[("tool.desktop", "python3 /usr/share/tool/main.py %f", "tool")],
      &["48x48/apps/tool.png"],
    );
    assert_eq!(icon_of("/usr/bin/python3", &data), None);
  }

  #[test]
  fn a_suite_has_the_icon_of_its_plain_start() {
    let data = data(
      &[
        ("a-letter.desktop", "/usr/bin/suite --letter %U", "letter"),
        ("suite.desktop", "/usr/bin/suite %U", "suite"),
        ("z-sheet.desktop", "/usr/bin/suite --sheet %U", "sheet"),
      ],
      &[
        "48x48/apps/letter.png",
        "48x48/apps/suite.png",
        "48x48/apps/sheet.png",
      ],
    );
    let suite = Some("48x48/apps/suite.png".to_owned());
    assert_eq!(icon_of("/usr/bin/suite", &data), suite);
  }

  #[test]
  fn what_is_in_the_folder_of_an_app_belongs_to_it() {
    let launcher = |file: &str| Launcher {
      name: "browser-stable".into(),
      file: Some(file.into()),
      arguments: 0,
      icon: "browser".into(),
    };
    let app = launcher("/opt/vendor/browser/start");
    let closeness = |path: &str| app.closeness(Path::new(path));
    let same_file = closeness("/opt/vendor/browser/start");
    assert_eq!(same_file, Some(Closeness::SameFile));
    let same_folder = closeness("/opt/vendor/browser/crash-handler");
    assert_eq!(same_folder, Some(Closeness::SameFolder));
    assert_eq!(closeness("/opt/vendor/mail/mail"), None);

    let shared = launcher("/usr/bin/browser-stable");
    assert_eq!(shared.closeness(Path::new("/usr/bin/bash")), None);
    let root = launcher("/opt/start");
    assert_eq!(root.closeness(Path::new("/opt/other")), None);
  }

  #[test]
  fn a_quoted_command_is_one_word() {
    let expected = Some(("/opt/My App/app".to_owned(), 1));
    assert_eq!(program(r#""/opt/My App/app" --new %U"#), expected);
  }
}
