//! Client Islands of this test site.

/// Client Island "note": a button that shows and hides a text. Its JS is loaded when the pointer or the keyboard focus
/// first reaches it (`load="hover"` on its `<script>`), so a page can be open for a long time before it asks for the file.
pub struct NoteView {
    pub label: &'static str,
    pub text: &'static str,
}
hermet::template!(NoteView, "components/note.html");
