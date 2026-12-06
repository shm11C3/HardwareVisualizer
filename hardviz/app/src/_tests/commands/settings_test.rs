#[cfg(test)]
mod tests {
  use crate::enums::{self, hardware};
  use crate::infrastructure;
  use crate::models;
  use crate::services::language_service;

  #[test]
  fn test_default_settings() {
    // Verify that default settings are correct
    let settings = models::settings::Settings::default();

    let expected = models::settings::Settings {
      version: infrastructure::app_identity::get_app_version(),
      language: language_service::get_default_language(),
      theme: enums::settings::Theme::System,
      navigation_layout: enums::settings::NavigationLayout::Grouped,
      ui_announcement_version: 0,
      display_targets: vec![
        hardware::HardwareType::Cpu,
        hardware::HardwareType::Memory,
        hardware::HardwareType::Gpu,
      ],
      power_display_targets: vec![
        enums::hardware::PowerDisplayTarget::Cpu,
        enums::hardware::PowerDisplayTarget::Gpu,
        enums::hardware::PowerDisplayTarget::Package,
      ],
      graph_size: enums::settings::GraphSize::XL,
      graph_fit_to_window: false,
      graph_margin_px: 32,
      line_graph_type: enums::settings::LineGraphType::Default,
      line_graph_border: true,
      line_graph_fill: true,
      line_graph_color: models::settings::LineGraphColorSettings {
        cpu: [75, 192, 192],
        memory: [255, 99, 132],
        gpu: [255, 206, 86],
      },
      line_graph_mix: true,
      line_graph_show_legend: true,
      line_graph_show_scale: false,
      line_graph_show_tooltip: true,
      background_img_opacity: 50,
      selected_background_img: None,
      transparent_ui: false,
      window_opacity: 86,
      glass_blur: 10,
      temperature_unit: enums::settings::TemperatureUnit::Celsius,
      burn_in_shift: false,
      burn_in_shift_mode: enums::settings::BurnInShiftMode::Jump,
      burn_in_shift_preset: enums::settings::BurnInShiftPreset::Aggressive,
      burn_in_shift_idle_only: true,
      burn_in_shift_options: None,
      text_selectable: false,
      close_to_tray: false,
      close_to_tray_choice_made: false,
      nsis_migration_notice_dismissed: false,
      external_component_guidance:
        models::settings::ExternalComponentGuidanceSettings::default(),
      elevated_startup_mode: false,
      tray_widget: crate::tray::widget::TrayWidgetSettings::default(),
      product_analytics: models::settings::ProductAnalyticsSettings {
        consent: models::settings::ProductAnalyticsConsent::Undecided,
        consent_version: 0,
        seed: None,
        cohort_month: None,
        reported_day: None,
        reported_month: None,
      },
    };

    assert_eq!(settings.version, expected.version,);
    assert_eq!(settings.language, expected.language);
    assert_eq!(settings.theme, expected.theme);
    assert_eq!(settings.navigation_layout, expected.navigation_layout);
    assert_eq!(
      settings.ui_announcement_version,
      expected.ui_announcement_version
    );
    assert_eq!(settings.display_targets, expected.display_targets,);
    assert_eq!(
      settings.power_display_targets,
      expected.power_display_targets
    );
    assert_eq!(settings.line_graph_border, expected.line_graph_border);
    assert_eq!(settings.graph_size, expected.graph_size);
    assert_eq!(settings.graph_fit_to_window, expected.graph_fit_to_window);
    assert_eq!(settings.graph_margin_px, expected.graph_margin_px);
    assert_eq!(settings.line_graph_type, expected.line_graph_type);
    assert_eq!(settings.line_graph_fill, expected.line_graph_fill);
    assert_eq!(settings.line_graph_color.cpu, expected.line_graph_color.cpu);
    assert_eq!(settings.line_graph_color.gpu, expected.line_graph_color.gpu);
    assert_eq!(
      settings.line_graph_color.memory,
      expected.line_graph_color.memory
    );
    assert_eq!(settings.line_graph_mix, expected.line_graph_mix);
    assert_eq!(
      settings.line_graph_show_legend,
      expected.line_graph_show_legend
    );
    assert_eq!(
      settings.line_graph_show_scale,
      expected.line_graph_show_scale
    );
    assert_eq!(
      settings.line_graph_show_tooltip,
      expected.line_graph_show_tooltip
    );
    assert_eq!(
      settings.background_img_opacity,
      expected.background_img_opacity
    );
    assert_eq!(
      settings.selected_background_img,
      expected.selected_background_img
    );
    assert_eq!(settings.transparent_ui, expected.transparent_ui);
    assert_eq!(settings.window_opacity, expected.window_opacity);
    assert_eq!(settings.glass_blur, expected.glass_blur);
    assert_eq!(settings.temperature_unit, expected.temperature_unit);
    assert_eq!(
      settings.external_component_guidance,
      expected.external_component_guidance
    );
    assert_eq!(
      settings.elevated_startup_mode,
      expected.elevated_startup_mode
    );
    assert_eq!(settings.product_analytics, expected.product_analytics);
  }

  #[test]
  fn test_set_language() {
    let mut settings = models::settings::Settings::default();
    let new_language = "es".to_string();

    assert!(settings.set_language(new_language.clone()).is_ok());
    assert_eq!(settings.language, new_language);
  }

  #[test]
  fn test_set_theme() {
    let mut settings = models::settings::Settings::default();
    let new_theme = enums::settings::Theme::Light;

    assert!(settings.set_theme(new_theme.clone()).is_ok());
    assert_eq!(settings.theme, new_theme);
  }

  #[test]
  fn test_set_display_targets() {
    let mut settings = models::settings::Settings::default();
    let targets = vec![hardware::HardwareType::Gpu, hardware::HardwareType::Memory];
    assert!(settings.set_display_targets(targets.clone()).is_ok());
    assert_eq!(settings.display_targets, targets);
  }

  #[test]
  fn test_set_graph_size() {
    let mut settings = models::settings::Settings::default();
    assert!(
      settings
        .set_graph_size(enums::settings::GraphSize::SM)
        .is_ok()
    );
    assert_eq!(settings.graph_size, enums::settings::GraphSize::SM);
  }

  #[test]
  fn test_set_graph_fit_to_window() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_graph_fit_to_window(true).is_ok());
    assert!(settings.graph_fit_to_window);
  }

  #[test]
  fn test_set_graph_margin_px() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_graph_margin_px(64).is_ok());
    assert_eq!(settings.graph_margin_px, 64);

    assert!(settings.set_graph_margin_px(201).is_ok());
    assert_eq!(settings.graph_margin_px, 200);
  }

  #[test]
  fn test_set_line_graph_type() {
    let mut settings = models::settings::Settings::default();
    assert!(
      settings
        .set_graph_size(enums::settings::GraphSize::SM)
        .is_ok()
    );
    assert_eq!(settings.graph_size, enums::settings::GraphSize::SM);
  }

  #[test]
  fn test_set_line_graph_border() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_line_graph_border(false).is_ok());
    assert!(!settings.line_graph_border);
  }

  #[test]
  fn test_set_line_graph_fill() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_line_graph_fill(false).is_ok());
    assert!(!settings.line_graph_fill);
  }

  #[test]
  fn test_set_line_graph_color() {
    let mut settings = models::settings::Settings::default();
    let new_color = "#ff0000".to_string();

    assert!(
      settings
        .set_line_graph_color(hardware::HardwareType::Cpu, new_color.clone())
        .is_ok()
    );
    assert_eq!(settings.line_graph_color.cpu, [255, 0, 0]);
  }

  #[test]
  fn test_set_invalid_line_graph_color() {
    let mut settings = models::settings::Settings::default();
    let invalid_color = "invalid_color".to_string();

    assert!(
      settings
        .set_line_graph_color(hardware::HardwareType::Cpu, invalid_color)
        .is_err()
    );
  }

  #[test]
  fn test_set_line_graph_color_invalid() {
    let mut settings = models::settings::Settings::default();
    let new_color = "invalid_color".to_string();
    assert!(
      settings
        .set_line_graph_color(hardware::HardwareType::Cpu, new_color)
        .is_err()
    );
  }

  #[test]
  fn test_set_line_graph_mix() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_line_graph_mix(false).is_ok());
    assert!(!settings.line_graph_mix);
  }

  #[test]
  fn test_set_line_graph_show_legend() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_line_graph_show_legend(false).is_ok());
    assert!(!settings.line_graph_show_legend);
  }

  #[test]
  fn test_set_line_graph_show_scale() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_line_graph_show_scale(false).is_ok());
    assert!(!settings.line_graph_show_scale);
  }

  #[test]
  fn test_set_line_graph_show_tooltip() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_line_graph_show_tooltip(false).is_ok());
    assert!(!settings.line_graph_show_tooltip);
  }

  #[test]
  fn test_set_background_img_opacity() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_background_img_opacity(100).is_ok());
    assert_eq!(settings.background_img_opacity, 100);
  }

  #[test]
  fn test_set_glass_blur() {
    let mut settings = models::settings::Settings::default();
    assert!(settings.set_glass_blur(18).is_ok());
    assert_eq!(settings.glass_blur, 18);
  }

  #[test]
  fn test_set_selected_background_img() {
    let mut settings = models::settings::Settings::default();
    let img_path = Some("path/to/image.png".to_string());
    assert!(
      settings
        .set_selected_background_img(img_path.clone())
        .is_ok()
    );
    assert_eq!(settings.selected_background_img, img_path);
  }

  #[test]
  fn test_set_temperature_unit() {
    let mut settings = models::settings::Settings::default();
    let unit = enums::settings::TemperatureUnit::Fahrenheit;
    assert!(settings.set_temperature_unit(unit.clone()).is_ok());
    assert_eq!(settings.temperature_unit, unit);
  }
}
