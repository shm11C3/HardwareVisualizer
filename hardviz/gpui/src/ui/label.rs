//! Text that assistive technology can read. GPUI reports only text with an id that
//! no other text of the frame has, and leaves out the rest without a word.

use std::{
  cell::{Cell, RefCell},
  collections::HashMap,
  panic::Location,
};

use gpui::{
  AnyElement, AnyWindowHandle, App, Bounds, Element, ElementId, GlobalElementId,
  InspectorElementId, IntoElement, LayoutId, Pixels, Role, SharedString, Text, Window,
  div, prelude::*,
};

type Place = (AnyWindowHandle, GlobalElementId);

thread_local! {
  /// How many texts each place in the code has added to an element of this frame.
  static ADDED: RefCell<HashMap<Place, u64>> = RefCell::default();
  static IN_NAMED: Cell<bool> = const { Cell::new(false) };
}

/// Text on its own. Inside of something whose name repeats it, wrap that in [`named`].
#[track_caller]
pub fn label(text: impl Into<SharedString>) -> Label {
  Label {
    text: text.into(),
    level: None,
    place: ElementId::CodeLocation(*Location::caller()),
  }
}

/// The title of a screen is a heading of level 1, that of a part of it of level 2.
#[track_caller]
pub fn heading_label(text: impl Into<SharedString>, level: usize) -> Label {
  Label {
    level: Some(level),
    ..label(text)
  }
}

pub struct Label {
  text: SharedString,
  level: Option<usize>,
  place: ElementId,
}

impl Label {
  /// Counts the texts from one place in the code, such as those of a loop. A text
  /// that changes keeps its id this way, so it is not reported as a new one.
  fn id(&self, window: &mut Window, cx: &mut App) -> ElementId {
    let handle = window.window_handle();
    let place = self.place.clone();
    let count = window.with_global_id(place, |place, _| {
      ADDED.with_borrow_mut(|added| {
        if added.is_empty() {
          // Runs after the frame.
          cx.defer(|_| ADDED.with_borrow_mut(HashMap::clear));
        }
        let count = added.entry((handle, place.clone())).or_default();
        *count += 1;
        *count
      })
    });
    ElementId::NamedChild(self.place.clone().into(), count.to_string().into())
  }

  fn element(&self, window: &mut Window, cx: &mut App) -> AnyElement {
    let text = self.text.clone();
    if !window.is_a11y_active() || IN_NAMED.get() || text.is_empty() {
      return text.into_any_element();
    }
    let id = self.id(window, cx);
    match self.level {
      Some(level) => div()
        .id(id)
        .role(Role::Heading)
        .aria_level(level)
        .aria_label(text.clone())
        .child(text)
        .into_any_element(),
      None => Text::new(id, text).into_any_element(),
    }
  }
}

impl Element for Label {
  type RequestLayoutState = AnyElement;
  type PrepaintState = ();

  fn id(&self) -> Option<ElementId> {
    None
  }

  fn source_location(&self) -> Option<&'static Location<'static>> {
    None
  }

  fn request_layout(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    window: &mut Window,
    cx: &mut App,
  ) -> (LayoutId, AnyElement) {
    let mut element = self.element(window, cx);
    (element.request_layout(window, cx), element)
  }

  fn prepaint(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    _: Bounds<Pixels>,
    element: &mut AnyElement,
    window: &mut Window,
    cx: &mut App,
  ) {
    element.prepaint(window, cx);
  }

  fn paint(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    _: Bounds<Pixels>,
    element: &mut AnyElement,
    (): &mut (),
    window: &mut Window,
    cx: &mut App,
  ) {
    element.paint(window, cx);
  }
}

/// A control or a row whose name says every text in it, so that none is read twice.
pub fn named(element: impl IntoElement) -> Named {
  Named(element.into_any_element())
}

pub struct Named(AnyElement);

impl Element for Named {
  type RequestLayoutState = ();
  type PrepaintState = ();

  fn id(&self) -> Option<ElementId> {
    None
  }

  fn source_location(&self) -> Option<&'static Location<'static>> {
    None
  }

  fn request_layout(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    window: &mut Window,
    cx: &mut App,
  ) -> (LayoutId, ()) {
    let was_in_named = IN_NAMED.replace(true);
    let layout = self.0.request_layout(window, cx);
    IN_NAMED.set(was_in_named);
    (layout, ())
  }

  fn prepaint(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    _: Bounds<Pixels>,
    (): &mut (),
    window: &mut Window,
    cx: &mut App,
  ) {
    self.0.prepaint(window, cx);
  }

  fn paint(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    _: Bounds<Pixels>,
    (): &mut (),
    (): &mut (),
    window: &mut Window,
    cx: &mut App,
  ) {
    self.0.paint(window, cx);
  }
}

#[cfg(test)]
mod tests {
  use gpui::{Context, Render, TestAppContext, VisualTestContext};
  use serde_json::Value;

  use super::*;

  struct Screen(Vec<&'static str>);

  impl Render for Screen {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
      div()
        .child(heading_label("Readings", 1))
        .children(self.0.iter().map(|reading| label(*reading)))
    }
  }

  /// The ids and names of the texts, in the order of the ids.
  fn texts(cx: &mut VisualTestContext) -> Vec<(String, String)> {
    let tree = cx.update(|window, cx| {
      window.draw(cx).clear(cx);
      window.debug_a11y_tree_json().unwrap()
    });
    let tree: Value = serde_json::from_str(&tree).unwrap();
    let nodes = tree["nodes"].as_object().unwrap().iter();
    let texts = nodes.filter_map(|(id, node)| {
      let name = match node["aria"]["role"].as_str()? {
        "Label" => &node["aria"]["value"],
        "Heading" => &node["aria"]["label"],
        _ => return None,
      };
      Some((id.clone(), name.as_str()?.to_owned()))
    });
    let mut texts = texts.collect::<Vec<_>>();
    texts.sort();
    texts
  }

  #[gpui::test]
  fn equal_texts_are_all_read_and_a_changed_one_stays_the_same_node(
    cx: &mut TestAppContext,
  ) {
    let (screen, cx) = cx.add_window_view(|_, _| Screen(vec!["—", "—", "5%"]));
    cx.simulate_accessibility_activation();
    let names = |texts: &[(String, String)]| {
      let mut names: Vec<_> = texts.iter().map(|(_, name)| name.clone()).collect();
      names.sort();
      names
    };
    let before = texts(cx);
    assert_eq!(names(&before), ["5%", "Readings", "—", "—"]);
    assert_eq!(texts(cx), before);

    screen.update(cx, |screen, cx| {
      screen.0[2] = "6%";
      cx.notify();
    });
    let after = texts(cx);
    assert_eq!(names(&after), ["6%", "Readings", "—", "—"]);
    let ids = |texts: &[(String, String)]| {
      texts.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&after), ids(&before));
  }
}
