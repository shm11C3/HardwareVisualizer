//! The icons of the running processes. They are read once per app, because the list
//! is read every few seconds and an icon does not change while its app runs.

use std::{
  collections::{HashMap, HashSet},
  path::PathBuf,
  sync::Arc,
};

use gpui::RenderImage;
use hardviz_core::{
  models::hardware::ProcessInfo, platform::process_executable::ProcessKey,
};

pub fn key(process: &ProcessInfo) -> ProcessKey {
  (process.pid as u32, process.start_time)
}

#[derive(Default)]
pub struct ProcessIcons {
  /// What stands for the app of each process. `None` when nothing does.
  files: HashMap<ProcessKey, Option<PathBuf>>,
  /// `None` for an app without an icon.
  pictures: HashMap<PathBuf, Option<Arc<RenderImage>>>,
}

impl ProcessIcons {
  pub fn of(&self, process: &ProcessInfo) -> Option<Arc<RenderImage>> {
    let file = self.files.get(&key(process))?.as_ref()?;
    self.pictures.get(file)?.clone()
  }

  /// Forgets the processes that have ended and returns those that are new.
  pub fn follow(&mut self, processes: &[ProcessInfo]) -> Vec<ProcessKey> {
    let running: HashSet<ProcessKey> = processes.iter().map(key).collect();
    self.files.retain(|process, _| running.contains(process));
    let is_new = |process: &ProcessKey| !self.files.contains_key(process);
    running.into_iter().filter(is_new).collect()
  }

  /// The apps whose icon does not have to be read again. An app that has ended stays
  /// among them, because most are started again.
  pub fn known(&self) -> HashSet<PathBuf> {
    self.pictures.keys().cloned().collect()
  }

  /// Takes what was found for `asked`.
  pub fn add(
    &mut self,
    asked: Vec<ProcessKey>,
    mut files: HashMap<ProcessKey, PathBuf>,
    mut pictures: HashMap<PathBuf, Arc<RenderImage>>,
  ) {
    for process in asked {
      let file = files.remove(&process);
      if let Some(file) = &file
        && !self.pictures.contains_key(file)
      {
        self.pictures.insert(file.clone(), pictures.remove(file));
      }
      self.files.insert(process, file);
    }
  }
}

#[cfg(test)]
mod tests {
  use image::{Frame, RgbaImage};

  use super::*;

  fn process(pid: i32, start_time: u64) -> ProcessInfo {
    ProcessInfo {
      pid,
      start_time,
      name: "app".into(),
      cpu_usage: 0.,
      memory_usage: 0.,
      gpu_usage: None,
    }
  }

  #[test]
  fn each_process_and_each_app_is_asked_for_once() {
    let picture = || Arc::new(RenderImage::new(vec![Frame::new(RgbaImage::new(1, 1))]));
    let app = PathBuf::from("app");
    let mut icons = ProcessIcons::default();
    let first = [process(1, 10), process(2, 10)];
    let mut asked = icons.follow(&first);
    asked.sort();
    assert_eq!(asked, [(1, 10), (2, 10)]);

    // The second has no file.
    let drawn = picture();
    let files = HashMap::from([((1, 10), app.clone())]);
    icons.add(asked, files, HashMap::from([(app.clone(), drawn.clone())]));
    assert_eq!(icons.of(&first[0]), Some(drawn.clone()));
    assert_eq!(icons.of(&first[1]), None);
    assert!(icons.follow(&first).is_empty());
    assert_eq!(icons.known(), HashSet::from([app.clone()]));

    // Another process has the PID now, of the same app.
    let next = [process(1, 20)];
    assert_eq!(icons.of(&next[0]), None);
    let asked = icons.follow(&next);
    assert_eq!(asked, [(1, 20)]);
    icons.add(asked, HashMap::from([((1, 20), app)]), HashMap::new());
    assert_eq!(icons.of(&next[0]), Some(drawn));
    assert_eq!(icons.files.len(), 1);
  }
}
