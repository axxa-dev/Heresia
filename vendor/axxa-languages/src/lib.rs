//! The languages of an application.
//!
//! English is written in its code, as whole sentences, and is all that comes with it. Every other language is a gettext
//! file, keyed by the English sentence, which a person has fetched or adds. It changes words, never what anything does.
//!
//! | Part | For |
//! |---|---|
//! | [`Language`], [`Catalog`], [`PluralRule`] | Reading a file. It needs nothing else, also in a guest of WebAssembly |
//! | [`Words`], [`say!`], [`title!`], [`fill`] | Writing in the language in force |
//! | `kept`, a feature | What is offered for a version, and the files on this device |
//! | `collect`, a feature | The tools: the template out of the code, files brought up to date with it, the offer |
//!
//! It knows no application, no window and no network. The application says which version it is, brings the bytes from where
//! they are published, and gives these types on under its own name.

mod catalog;
#[cfg(feature = "collect")]
pub mod collect;
#[cfg(feature = "kept")]
pub mod kept;
mod plural;
mod tag;
mod words;

pub use catalog::{
    CONTEXT, Catalog, MAX_FILE_BYTES, MAX_MESSAGES, MAX_NAME_CHARS, MAX_TRANSLATION_CHARS, Message, ParseError,
    Problem, placeholders, quote,
};
pub use plural::{MAX_FORMS, PluralRule};
pub use tag::{BadTag, Language, MAX_TAG};
pub use words::{MOST_READ, Words, fill, fits, sentence};
