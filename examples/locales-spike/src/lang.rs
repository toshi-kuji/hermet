//! The site's languages, once.

#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
    #[locale(tag = "pt-BR")]
    PtBr,
    Ar,
}

impl Lang {
    /// A text of the site in this language. (Where a site keeps its texts is #303; here it is a match.)
    pub fn hello(self) -> &'static str {
        match self {
            Lang::En => "Hello",
            Lang::Ja => "こんにちは",
            Lang::PtBr => "Olá",
            Lang::Ar => "مرحبا",
        }
    }
}
