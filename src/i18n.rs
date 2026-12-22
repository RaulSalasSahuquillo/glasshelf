//! Minimal localisation of the dock's own UI strings.
//!
//! English is the default; Spanish is used when requested. Application
//! names and desktop actions come from the `.desktop` files, which are localised by
//! the applications themselves, so they are not handled here.
//!
//! Precedence order:
//! 1. `GLASSDOCK_LANG` environment variable (explicit process override)
//! 2. `"language"` in `settings.json` (set by the installer or `glassdock set-lang`)
//! 3. System locale (`LC_ALL`, `LC_MESSAGES`, `LANG`)
//! 4. English fallback

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Es,
}

/// Every string the dock draws by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    NewWindow,
    MinimizeOne,
    MinimizeAll,
    CloseOne,
    CloseAll,
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    Unpin,
    Pin,
    AddPrompt,
    SettingsMenu,
    ForgetRecent,
    SettingsTitle,
    SecAppearance,
    TabAppearance,
    SecWidgets,
    DockStyle,
    StyleFloating,
    StyleTaskbar,
    TaskbarOutline,
    TaskbarOutlineHint,
    HoverGlow,
    HoverGlowHint,
    BgOpacity,
    ShowAppMenu,
    ShowAppMenuHint,
    ShowClock,
    ShowClockHint,
    ShowBattery,
    ShowBatteryHint,
    ShowWifi,
    ShowWifiHint,
    Applications,
    WifiOffline,
    WifiEthernet,
    BatteryCharging,
    BatteryLabel,
    DockPosition,
    PosBottom,
    PosTop,
    PosLeft,
    PosRight,
    AutoHide,
    AutoHideHint,
    LiveGlass,
    LiveGlassHint,
    OutlineSystem,
    OutlineSystemHint,
    Magnification,
    MagnificationHint,
    Zoom,
    WindowPreview,
    WindowPreviewHint,
    SecRecommended,
    ShowRecommended,
    ShowRecommendedHint,
    RecommendedCount,
    ClearHistory,
    HistoryCleared,
    SecEffects,
    BlurDock,
    BlurDockHint,
    BlurOverview,
    BlurOverviewHint,
}

/// Picks a language from a locale string such as `es_ES.UTF-8`.
pub fn parse_lang(locale: &str) -> Lang {
    if locale.trim().to_ascii_lowercase().starts_with("es") {
        Lang::Es
    } else {
        Lang::En
    }
}

fn resolve_with(env_override: Option<&str>, setting: Option<&str>, locale: Option<&str>) -> Lang {
    fn nonempty(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|v| !v.is_empty() && *v != "C" && *v != "POSIX")
    }
    if let Some(v) = nonempty(env_override) {
        return parse_lang(v);
    }
    if let Some(v) = nonempty(setting) {
        return parse_lang(v);
    }
    if let Some(v) = nonempty(locale) {
        return parse_lang(v);
    }
    Lang::En
}

fn first_nonempty_env(vars: &[&str]) -> Option<String> {
    for var in vars {
        if let Ok(v) = std::env::var(var) {
            let trimmed = v.trim();
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Resolves the UI language, giving `GLASSDOCK_LANG` priority over `settings.json`,
/// then `LC_ALL` / `LC_MESSAGES` / `LANG`.
pub fn resolve(setting: Option<&str>) -> Lang {
    let env_override = first_nonempty_env(&["GLASSDOCK_LANG"]);
    let locale = first_nonempty_env(&["LC_ALL", "LC_MESSAGES", "LANG"]);
    resolve_with(env_override.as_deref(), setting, locale.as_deref())
}

/// Detects the language from the environment alone.
pub fn detect() -> Lang {
    resolve(None)
}

static ACTIVE_LANG: AtomicU8 = AtomicU8::new(0);

/// Synchronizes the active UI language from `settings.json` (respecting `GLASSDOCK_LANG`).
pub fn sync_from_settings(setting: Option<&str>) {
    let code = match resolve(setting) {
        Lang::En => 1,
        Lang::Es => 2,
    };
    ACTIVE_LANG.store(code, Ordering::Relaxed);
}

/// The active language of this process.
pub fn lang() -> Lang {
    match ACTIVE_LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Es,
        _ => {
            let detected = detect();
            ACTIVE_LANG.store(
                match detected {
                    Lang::En => 1,
                    Lang::Es => 2,
                },
                Ordering::Relaxed,
            );
            detected
        }
    }
}

/// Translates `msg` into the language of this process.
pub fn tr(msg: Msg) -> &'static str {
    translate(lang(), msg)
}

/// Translates `msg` into an explicit language.
pub fn translate(lang: Lang, msg: Msg) -> &'static str {
    match (lang, msg) {
        (Lang::En, Msg::NewWindow) => "New window",
        (Lang::En, Msg::MinimizeOne) => "Minimize",
        (Lang::En, Msg::MinimizeAll) => "Minimize all",
        (Lang::En, Msg::CloseOne) => "Close",
        (Lang::En, Msg::CloseAll) => "Close all windows",
        (Lang::En, Msg::MoveLeft) => "Move left",
        (Lang::En, Msg::MoveRight) => "Move right",
        (Lang::En, Msg::MoveUp) => "Move up",
        (Lang::En, Msg::MoveDown) => "Move down",
        (Lang::En, Msg::Unpin) => "Remove from dock",
        (Lang::En, Msg::Pin) => "Keep in dock",
        (Lang::En, Msg::AddPrompt) => "Add to dock",
        (Lang::En, Msg::SettingsMenu) => "Dock settings…",
        (Lang::En, Msg::ForgetRecent) => "Remove from recommendations",
        (Lang::En, Msg::SettingsTitle) => "GlassDock Settings",
        (Lang::En, Msg::SecAppearance) => "Appearance",
        (Lang::En, Msg::TabAppearance) => "Appearance",
        (Lang::En, Msg::SecWidgets) => "Bar & widgets",
        (Lang::En, Msg::DockStyle) => "Dock style",
        (Lang::En, Msg::StyleFloating) => "Floating dock",
        (Lang::En, Msg::StyleTaskbar) => "Compact bar",
        (Lang::En, Msg::TaskbarOutline) => "Compact bar outline",
        (Lang::En, Msg::TaskbarOutlineHint) => "Shows the glass border around the compact bar",
        (Lang::En, Msg::HoverGlow) => "Cursor glow",
        (Lang::En, Msg::HoverGlowHint) => "Soft light on the glass that follows the pointer",
        (Lang::En, Msg::BgOpacity) => "Background opacity",
        (Lang::En, Msg::ShowAppMenu) => "App menu button",
        (Lang::En, Msg::ShowAppMenuHint) => "Shows an icon to open your application launcher",
        (Lang::En, Msg::ShowClock) => "Clock & date",
        (Lang::En, Msg::ShowClockHint) => "Shows the current time and date in the bar",
        (Lang::En, Msg::ShowBattery) => "Battery level",
        (Lang::En, Msg::ShowBatteryHint) => "Shows battery percentage and charging state",
        (Lang::En, Msg::ShowWifi) => "Wi-Fi & network",
        (Lang::En, Msg::ShowWifiHint) => "Shows wireless signal strength or wired status",
        (Lang::En, Msg::Applications) => "Applications",
        (Lang::En, Msg::WifiOffline) => "Disconnected",
        (Lang::En, Msg::WifiEthernet) => "Wired network",
        (Lang::En, Msg::BatteryCharging) => "Charging",
        (Lang::En, Msg::BatteryLabel) => "Battery",
        (Lang::En, Msg::DockPosition) => "Position on screen",
        (Lang::En, Msg::PosBottom) => "Bottom",
        (Lang::En, Msg::PosTop) => "Top",
        (Lang::En, Msg::PosLeft) => "Left",
        (Lang::En, Msg::PosRight) => "Right",
        (Lang::En, Msg::AutoHide) => "Hide automatically",
        (Lang::En, Msg::AutoHideHint) => "Shows when the pointer touches the edge of the screen where the dock sits",
        (Lang::En, Msg::LiveGlass) => "Live glass",
        (Lang::En, Msg::LiveGlassHint) => "Shows what moves behind the dock as it happens",
        (Lang::En, Msg::OutlineSystem) => "Outline follows system colour",
        (Lang::En, Msg::OutlineSystemHint) => "The edge takes the accent colour of the desktop",
        (Lang::En, Msg::Magnification) => "Magnification",
        (Lang::En, Msg::MagnificationHint) => "Icons grow as the pointer passes over them",
        (Lang::En, Msg::Zoom) => "Zoom level",
        (Lang::En, Msg::WindowPreview) => "Window previews",
        (Lang::En, Msg::WindowPreviewHint) => "Shows a thumbnail when hovering over an open app",
        (Lang::En, Msg::SecRecommended) => "Recommended apps",
        (Lang::En, Msg::ShowRecommended) => "Show recommended apps",
        (Lang::En, Msg::ShowRecommendedHint) => {
            "Recently and frequently used apps that are closed and not kept in the dock"
        }
        (Lang::En, Msg::RecommendedCount) => "Number of recommended apps",
        (Lang::En, Msg::ClearHistory) => "Clear usage history",
        (Lang::En, Msg::HistoryCleared) => "History cleared",
        (Lang::En, Msg::SecEffects) => "Compositor effects",
        (Lang::En, Msg::BlurDock) => "Compositor blur behind the dock",
        (Lang::En, Msg::BlurDockHint) => "The compositor blurs what is behind the dock (Hyprland, KDE)",
        (Lang::En, Msg::BlurOverview) => "Blur in the overview (overview3d)",
        (Lang::En, Msg::BlurOverviewHint) => "Blurs the desktop behind the 3D overview (Hyprland)",
        (Lang::Es, Msg::NewWindow) => "Nueva ventana",
        (Lang::Es, Msg::MinimizeOne) => "Minimizar",
        (Lang::Es, Msg::MinimizeAll) => "Minimizar todas",
        (Lang::Es, Msg::CloseOne) => "Cerrar",
        (Lang::Es, Msg::CloseAll) => "Cerrar todas las ventanas",
        (Lang::Es, Msg::MoveLeft) => "Mover a la izquierda",
        (Lang::Es, Msg::MoveRight) => "Mover a la derecha",
        (Lang::Es, Msg::MoveUp) => "Mover hacia arriba",
        (Lang::Es, Msg::MoveDown) => "Mover hacia abajo",
        (Lang::Es, Msg::Unpin) => "Quitar del dock",
        (Lang::Es, Msg::Pin) => "Fijar en el dock",
        (Lang::Es, Msg::AddPrompt) => "Añadir al dock",
        (Lang::Es, Msg::SettingsMenu) => "Ajustes del dock…",
        (Lang::Es, Msg::ForgetRecent) => "Quitar de recomendadas",
        (Lang::Es, Msg::SettingsTitle) => "Ajustes de GlassDock",
        (Lang::Es, Msg::SecAppearance) => "Apariencia",
        (Lang::Es, Msg::TabAppearance) => "Apariencia",
        (Lang::Es, Msg::SecWidgets) => "Barra y widgets",
        (Lang::Es, Msg::DockStyle) => "Estilo del dock",
        (Lang::Es, Msg::StyleFloating) => "Dock flotante",
        (Lang::Es, Msg::StyleTaskbar) => "Barra compacta",
        (Lang::Es, Msg::TaskbarOutline) => "Contorno en barra compacta",
        (Lang::Es, Msg::TaskbarOutlineHint) => "Muestra el borde de cristal alrededor de la barra compacta",
        (Lang::Es, Msg::HoverGlow) => "Brillo al pasar el cursor",
        (Lang::Es, Msg::HoverGlowHint) => "Luz suave en el cristal que sigue al puntero",
        (Lang::Es, Msg::BgOpacity) => "Opacidad del fondo",
        (Lang::Es, Msg::ShowAppMenu) => "Botón del menú de apps",
        (Lang::Es, Msg::ShowAppMenuHint) => "Muestra un icono para abrir el lanzador de aplicaciones",
        (Lang::Es, Msg::ShowClock) => "Hora y fecha",
        (Lang::Es, Msg::ShowClockHint) => "Muestra la hora y fecha actuales en la barra",
        (Lang::Es, Msg::ShowBattery) => "Nivel de batería",
        (Lang::Es, Msg::ShowBatteryHint) => "Muestra el porcentaje de batería y estado de carga",
        (Lang::Es, Msg::ShowWifi) => "Wi-Fi y red",
        (Lang::Es, Msg::ShowWifiHint) => "Muestra la intensidad de señal inalámbrica o conexión por cable",
        (Lang::Es, Msg::Applications) => "Aplicaciones",
        (Lang::Es, Msg::WifiOffline) => "Desconectado",
        (Lang::Es, Msg::WifiEthernet) => "Red por cable",
        (Lang::Es, Msg::BatteryCharging) => "Cargando",
        (Lang::Es, Msg::BatteryLabel) => "Batería",
        (Lang::Es, Msg::DockPosition) => "Posición en pantalla",
        (Lang::Es, Msg::PosBottom) => "Abajo",
        (Lang::Es, Msg::PosTop) => "Arriba",
        (Lang::Es, Msg::PosLeft) => "Izquierda",
        (Lang::Es, Msg::PosRight) => "Derecha",
        (Lang::Es, Msg::AutoHide) => "Ocultar automáticamente",
        (Lang::Es, Msg::AutoHideHint) => "Aparece al llevar el puntero al borde de la pantalla donde está el dock",
        (Lang::Es, Msg::LiveGlass) => "Cristal en vivo",
        (Lang::Es, Msg::LiveGlassHint) => "Muestra en tiempo real lo que se mueve detrás",
        (Lang::Es, Msg::OutlineSystem) => "Contorno con el color del sistema",
        (Lang::Es, Msg::OutlineSystemHint) => "El borde toma el color de acento del escritorio",
        (Lang::Es, Msg::Magnification) => "Ampliación",
        (Lang::Es, Msg::MagnificationHint) => "Los iconos crecen al pasar el puntero",
        (Lang::Es, Msg::Zoom) => "Nivel de zoom",
        (Lang::Es, Msg::WindowPreview) => "Vista previa de ventanas",
        (Lang::Es, Msg::WindowPreviewHint) => "Muestra una miniatura al pasar el puntero sobre una app abierta",
        (Lang::Es, Msg::SecRecommended) => "Apps recomendadas",
        (Lang::Es, Msg::ShowRecommended) => "Mostrar apps recomendadas",
        (Lang::Es, Msg::ShowRecommendedHint) => {
            "Apps usadas reciente o frecuentemente que están cerradas y no fijadas en el dock"
        }
        (Lang::Es, Msg::RecommendedCount) => "Número de apps recomendadas",
        (Lang::Es, Msg::ClearHistory) => "Borrar historial de uso",
        (Lang::Es, Msg::HistoryCleared) => "Historial borrado",
        (Lang::Es, Msg::SecEffects) => "Efectos del compositor",
        (Lang::Es, Msg::BlurDock) => "Desenfoque del compositor en el dock",
        (Lang::Es, Msg::BlurDockHint) => "El compositor difumina lo que hay detrás del dock (Hyprland, KDE)",
        (Lang::Es, Msg::BlurOverview) => "Desenfoque en la vista general (overview3d)",
        (Lang::Es, Msg::BlurOverviewHint) => "Difumina el escritorio detrás de la vista general 3D (Hyprland)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Msg; 66] = [
        Msg::NewWindow,
        Msg::MinimizeOne,
        Msg::MinimizeAll,
        Msg::CloseOne,
        Msg::CloseAll,
        Msg::MoveLeft,
        Msg::MoveRight,
        Msg::MoveUp,
        Msg::MoveDown,
        Msg::Unpin,
        Msg::Pin,
        Msg::AddPrompt,
        Msg::SettingsMenu,
        Msg::ForgetRecent,
        Msg::SettingsTitle,
        Msg::SecAppearance,
        Msg::TabAppearance,
        Msg::SecWidgets,
        Msg::DockStyle,
        Msg::StyleFloating,
        Msg::StyleTaskbar,
        Msg::TaskbarOutline,
        Msg::TaskbarOutlineHint,
        Msg::HoverGlow,
        Msg::HoverGlowHint,
        Msg::BgOpacity,
        Msg::ShowAppMenu,
        Msg::ShowAppMenuHint,
        Msg::ShowClock,
        Msg::ShowClockHint,
        Msg::ShowBattery,
        Msg::ShowBatteryHint,
        Msg::ShowWifi,
        Msg::ShowWifiHint,
        Msg::Applications,
        Msg::WifiOffline,
        Msg::WifiEthernet,
        Msg::BatteryCharging,
        Msg::BatteryLabel,
        Msg::DockPosition,
        Msg::PosBottom,
        Msg::PosTop,
        Msg::PosLeft,
        Msg::PosRight,
        Msg::AutoHide,
        Msg::AutoHideHint,
        Msg::LiveGlass,
        Msg::LiveGlassHint,
        Msg::OutlineSystem,
        Msg::OutlineSystemHint,
        Msg::Magnification,
        Msg::MagnificationHint,
        Msg::Zoom,
        Msg::WindowPreview,
        Msg::WindowPreviewHint,
        Msg::SecRecommended,
        Msg::ShowRecommended,
        Msg::ShowRecommendedHint,
        Msg::RecommendedCount,
        Msg::ClearHistory,
        Msg::HistoryCleared,
        Msg::SecEffects,
        Msg::BlurDock,
        Msg::BlurDockHint,
        Msg::BlurOverview,
        Msg::BlurOverviewHint,
    ];

    #[test]
    fn spanish_locales_are_recognised() {
        assert_eq!(parse_lang("es_ES.UTF-8"), Lang::Es);
        assert_eq!(parse_lang("es"), Lang::Es);
        assert_eq!(parse_lang("ES_MX"), Lang::Es);
    }

    #[test]
    fn everything_else_is_english() {
        assert_eq!(parse_lang("en_US.UTF-8"), Lang::En);
        assert_eq!(parse_lang("C.UTF-8"), Lang::En);
        assert_eq!(parse_lang("de_DE"), Lang::En);
        assert_eq!(parse_lang(""), Lang::En);
    }

    #[test]
    fn resolve_uses_setting_when_env_override_absent() {
        assert_eq!(resolve_with(None, Some("es"), Some("en_US.UTF-8")), Lang::Es);
        assert_eq!(resolve_with(None, Some("en"), Some("es_ES.UTF-8")), Lang::En);
        assert_eq!(resolve_with(Some("en"), Some("es"), Some("es_ES.UTF-8")), Lang::En);
        assert_eq!(resolve_with(Some("es"), Some("en"), Some("en_US.UTF-8")), Lang::Es);
        assert_eq!(resolve_with(None, None, Some("es_ES.UTF-8")), Lang::Es);
        assert_eq!(resolve_with(None, None, Some("C")), Lang::En);
    }

    #[test]
    fn every_message_is_translated_and_non_empty() {
        for m in ALL {
            assert!(!translate(Lang::En, m).is_empty());
            assert!(!translate(Lang::Es, m).is_empty());
            assert_ne!(
                translate(Lang::En, m),
                translate(Lang::Es, m),
                "{m:?} should differ between languages"
            );
        }
    }
}
