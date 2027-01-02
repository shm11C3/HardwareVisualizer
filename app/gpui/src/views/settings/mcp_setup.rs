//! What to give an AI client so that it starts the app as its MCP server. The app does
//! not edit the configuration of other programs.

use gpui::{
  App, Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div,
  prelude::*, px,
};
use gpui_component::{ActiveTheme, WindowExt, button::Button, scroll::ScrollableElement};
use serde_json::json;

use crate::{
  appearance::theme::Palette,
  startup::{executable::executable, mcp::FLAG},
  text::i18n::{Text, message, t},
  ui::{
    clipboard::write_to_clipboard,
    label::label,
    parts::{failure_note, note, segmented},
  },
};

/// How the AI client shows the server.
const NAME: &str = "hardware-visualizer";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Client {
  ClaudeCode,
  Codex,
  Other,
}

impl Client {
  const ALL: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Other];

  fn name(self, cx: &App) -> SharedString {
    match self {
      Self::ClaudeCode => "Claude Code".into(),
      Self::Codex => "Codex".into(),
      Self::Other => t(cx, Text::SetupOther).into(),
    }
  }

  fn hint(self, cx: &App) -> SharedString {
    match self {
      Self::ClaudeCode | Self::Codex => {
        message::setup_command_hint(cx, self.name(cx)).into()
      }
      Self::Other => t(cx, Text::SetupJsonHint).into(),
    }
  }

  fn setup(self, app: &str, is_windows: bool) -> String {
    let add = match self {
      // Otherwise it holds only for the folder where the command runs.
      Self::ClaudeCode => "claude mcp add --scope user",
      Self::Codex => "codex mcp add",
      Self::Other => {
        // Shorter than what `serde_json` lays out.
        return [
          "{",
          "  \"mcpServers\": {",
          &format!("    \"{NAME}\": {{"),
          &format!("      \"command\": {},", json!(app)),
          &format!("      \"args\": [\"{FLAG}\"]"),
          "    }",
          "  }",
          "}",
        ]
        .join("\n");
      }
    };
    if is_windows {
      // PowerShell keeps a bare `--` from a program that npm has installed.
      format!("{add} {NAME} \"--\" \"{app}\" {FLAG}")
    } else {
      let app = app.replace('\'', r"'\''");
      format!("{add} {NAME} -- '{app}' {FLAG}")
    }
  }
}

/// The app, or why there is nothing to set up.
fn lasting(app: Result<String, String>) -> Result<String, Text> {
  let app = app.map_err(|error| {
    tracing::error!(%error, "could not find the app for an AI client");
    Text::SetupNoPath
  })?;
  // macOS starts an app there that was opened where it was downloaded.
  if app.contains("/AppTranslocation/") {
    return Err(Text::SetupMoveApp);
  }
  Ok(app)
}

pub fn open(window: &mut Window, cx: &mut App) {
  let setup = cx.new(|_| McpSetup {
    app: lasting(executable()),
    client: Client::ClaudeCode,
    is_copied: false,
    failed_copies: 0,
  });
  window.open_dialog(cx, move |dialog, _, cx| {
    dialog
      .title(t(cx, Text::SetupOpen))
      .w(px(600.))
      .child(setup.clone())
  });
}

struct McpSetup {
  app: Result<String, Text>,
  client: Client,
  is_copied: bool,
  /// How many times in a row.
  failed_copies: usize,
}

impl McpSetup {
  fn choose(&mut self, client: Client, cx: &mut Context<Self>) {
    self.client = client;
    self.is_copied = false;
    self.failed_copies = 0;
    cx.notify();
  }

  fn copy(&mut self, text: String, cx: &mut Context<Self>) {
    self.is_copied = write_to_clipboard(text, cx);
    self.failed_copies = if self.is_copied {
      0
    } else {
      self.failed_copies + 1
    };
    cx.notify();
  }
}

impl Render for McpSetup {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let content = div().flex().flex_col().gap_3();
    let app = match &self.app {
      Ok(app) => app,
      Err(reason) => return content.child(note(t(cx, *reason), cx)),
    };
    let text = self.client.setup(app, cfg!(windows));
    let clients = segmented(
      "ai-client",
      Client::ALL.map(|client| client.name(cx)),
      Client::ALL
        .iter()
        .position(|client| *client == self.client)
        .unwrap_or_default(),
      cx.listener(|this, index: &usize, _, cx| this.choose(Client::ALL[*index], cx)),
    );
    let shown = div()
      .max_h(px(220.))
      .p_3()
      .rounded_md()
      .bg(Palette::get(cx).muted)
      .font_family(cx.theme().mono_font_family.clone())
      .text_size(px(13.))
      .child(label(text.clone()))
      .overflow_y_scrollbar();
    let copy = Button::new("copy-mcp-setup")
      .outline()
      .label(t(
        cx,
        if self.is_copied {
          Text::Copied
        } else {
          Text::MenuCopy
        },
      ))
      .on_click(cx.listener(move |this, _, _, cx| this.copy(text.clone(), cx)));
    content
      .child(div().flex().child(clients))
      .child(note(self.client.hint(cx), cx))
      .child(shown)
      .child(div().flex().child(copy))
      .when(self.failed_copies > 0, |content| {
        let id = ("mcp-setup-copy-failed", self.failed_copies);
        content.child(failure_note(id, t(cx, Text::CopyFailed), cx))
      })
      .child(note(t(cx, Text::SetupWhenRunning), cx))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_command_survives_the_shell() {
    let windows = r"C:\Program Files\HardwareVisualizer\hardware-visualizer.exe";
    assert_eq!(
      Client::ClaudeCode.setup(windows, true),
      format!(
        r#"claude mcp add --scope user hardware-visualizer "--" "{windows}" --mcp"#
      )
    );
    assert_eq!(
      Client::Codex.setup("/home/o'neil/My Apps/hv.AppImage", false),
      r"codex mcp add hardware-visualizer -- '/home/o'\''neil/My Apps/hv.AppImage' --mcp"
    );
  }

  #[test]
  fn json_gives_back_the_same_path() {
    let windows = r"C:\Program Files\HardwareVisualizer\hardware-visualizer.exe";
    let text = Client::Other.setup(windows, true);
    let read: serde_json::Value = serde_json::from_str(&text).unwrap();
    let server = &read["mcpServers"]["hardware-visualizer"];
    assert_eq!(server["command"], windows);
    assert_eq!(server["args"], json!(["--mcp"]));
  }

  #[test]
  fn a_path_that_does_not_last_is_not_offered() {
    let translocated = "/private/var/folders/x/T/AppTranslocation/1-2/d/HardwareVisualizer.app/Contents/MacOS/hardware-visualizer";
    assert_eq!(lasting(Ok(translocated.into())), Err(Text::SetupMoveApp));
    assert_eq!(lasting(Err("gone".into())), Err(Text::SetupNoPath));
    let installed =
      "/Applications/HardwareVisualizer.app/Contents/MacOS/hardware-visualizer";
    assert_eq!(lasting(Ok(installed.into())).as_deref(), Ok(installed));
  }
}
