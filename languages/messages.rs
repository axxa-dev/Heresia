//! English source messages shared by the native window and the gettext tooling.
macro_rules! messages {
    ($($id:ident => $english:literal),+ $(,)?) => {
        #[derive(Clone, Copy)]
        pub enum Message { $($id),+ }

        impl Message {
            #[allow(dead_code, reason = "Only the catalog tools need to enumerate every message")]
            pub const ALL: &'static [Self] = &[$(Self::$id),+];

            pub const fn english(self) -> &'static str {
                match self { $(Self::$id => $english),+ }
            }
        }
    };
}

messages! {
    Apps => "Apps",
    Performance => "Performance",
    Services => "Services",
    Containers => "Containers",
    Moving => "Moving",
    DemoBanner => "Demo · read-only example data",
    Settings => "Settings",
    SettingsDialog => "Settings dialog",
    CloseSettings => "Close settings",
    Appearance => "Appearance",
    Tables => "Tables & columns",
    Navigation => "Navigation layout",
    Monitoring => "Monitoring",
    Binds => "Binds",
    Extensions => "Extensions",
    Permissions => "Permissions",
    Diagnostics => "Diagnostics",
    About => "About",
    NoSettings => "No matching settings",
    EditSearch => "Edit or clear the search to see other settings.",
    SavePreferences => "Save preferences",
    Language => "Language",
    LanguageHelp => "Choose the language of the interface. Untranslated text stays in English.",
    Theme => "Theme",
    DarkTheme => "Dark theme",
    DarkThemeHelp => "Pure black across the window, tables, panels and controls.",
    ReduceMotion => "Reduce motion",
    ReduceMotionHelp => "Switch workspaces, open docks and search without transitions.",
    AccentColor => "Accent color",
    Red => "Red",
    Green => "Green",
    Blue => "Blue",
    InterfaceScaling => "Interface scaling",
    Interface => "Interface",
    InterfaceAndText => "Interface and text",
    ScaleTextSeparately => "Scale text separately",
    ScaleTextHelp => "Give text its own size; the rest of the interface keeps the size above.",
    Text => "Text",
    Reset => "Reset",
    GraphicsRenderer => "Graphics renderer",
    GraphicsRestart => "A renderer change takes effect after restarting the application.",
    Panels => "Panels",
    PanelGap => "Space between panels",
    PanelGapHelp => "Every panel has a fine border. At 0 the panels touch and the borders read as lines; the most is 24.",
    Minimize => "Minimize window",
    Maximize => "Maximize window",
    Restore => "Restore window",
    CloseWindow => "Close window",
}

/// Every shipped catalog by canonical language tag. Include the source PO, not a duplicate table.
pub const CATALOGS: &[(&str, &str)] = &[("ro", include_str!("ro.po"))];
