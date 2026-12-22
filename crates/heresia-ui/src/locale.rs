use heresia_api::language::{Catalog, Language};
use std::sync::LazyLock;

#[path = "../../../languages/messages.rs"]
mod messages;
pub(crate) use messages::Message;

static CATALOGS: LazyLock<Vec<(Language, Catalog)>> = LazyLock::new(|| {
    messages::CATALOGS
        .iter()
        .filter_map(|&(tag, source)| {
            let catalog = Catalog::parse(source).ok()?;
            let language = catalog.language().filter(|value| value.tag() == tag)?;
            let (fitting, _) = catalog.without_problems(None);
            Some((language, fitting))
        })
        .collect()
});

fn catalog(language: Language) -> Option<&'static Catalog> {
    CATALOGS
        .iter()
        .find(|(tag, _)| *tag == language)
        .or_else(|| CATALOGS.iter().find(|(tag, _)| *tag == language.primary()))
        .map(|(_, catalog)| catalog)
}

pub(crate) fn choices() -> impl Iterator<Item = (Language, &'static str)> {
    std::iter::once((Language::ENGLISH, "English")).chain(
        CATALOGS
            .iter()
            .filter_map(|(tag, catalog)| catalog.name().map(|name| (*tag, name))),
    )
}

pub(crate) fn text(language: Language, message: Message) -> &'static str {
    let english = message.english();
    if language.is_english() {
        return english;
    }
    catalog(language)
        .and_then(|catalog| catalog.get(None, english))
        .unwrap_or(english)
}

impl crate::app::Workbench {
    pub(crate) fn text(&self, message: Message) -> &'static str {
        text(self.config.language, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolving_locale_uses_regional_fallback_without_redefining_english() {
        assert_eq!(
            text(Language::parse("ro-MD").unwrap(), Message::Settings),
            "Setări"
        );
        assert_eq!(
            text(Language::parse("fr").unwrap(), Message::Settings),
            "Settings"
        );
        assert_eq!(
            text(Language::parse("en-GB").unwrap(), Message::Settings),
            "Settings"
        );
        assert!(choices().any(|(tag, name)| tag.tag() == "ro" && name == "Română"));
    }
}
