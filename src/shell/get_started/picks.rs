//! Which programs the Get started page offers (#2439): data, one row a
//! kind of program. Each names the App Center's ids that can fill it, the
//! preferred one first; the first one the catalogue lists is offered, and
//! a kind none of whose ids it lists is not shown. Nothing here is
//! bundled or downloaded: the catalogue says where each program comes
//! from, and the App Center installs it.

/// A kind of program most people need, and what can fill it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    /// What the row is called.
    pub category: &'static str,
    /// The App Center's ids (winget's: `Mozilla.Firefox`), the preferred
    /// one first.
    pub ids: &'static [&'static str],
}

/// The page's rows, in the order shown.
pub const PICKS: &[Pick] = &[
    Pick { category: "Web browser", ids: &["Mozilla.Firefox"] },
    Pick { category: "Mail", ids: &["Mozilla.Thunderbird"] },
    Pick { category: "Office", ids: &["TheDocumentFoundation.LibreOffice"] },
    Pick { category: "Media player", ids: &["VideoLAN.VLC"] },
    Pick { category: "Archiver", ids: &["7zip.7zip"] },
    Pick { category: "Text editor", ids: &["Notepad++.Notepad++"] },
];
