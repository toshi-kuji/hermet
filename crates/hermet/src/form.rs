//! A form's input, declared as a type with rules on its fields (`#[derive(hermet::FormInput)]`), and what a form shows
//! again when a rule is not met: the values as sent and the reason of each field ([`FormState`]).
//!
//! The handler still decides what happens. `form.read::<T>()` gives the checked input, or the state to show with
//! `Reject::Invalid` (422); a check that needs the database or the session stays in the handler, which adds its reason to
//! the same state ([`FormState::refuse`]).

use crate::{EmbeddableTemplate, FormData, Markup, Reject};

/// Why one field was not accepted.
///
/// Values may be added later, so a `match` on it in a site needs a `_ =>` arm (`#[non_exhaustive]`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reason {
    /// Nothing was entered (spaces alone count as nothing) in a field that is `required`, or in a number
    Missing,
    /// Text of fewer than `min` characters
    TooShort { min: usize },
    /// Text of more than `max` characters
    TooLong { max: usize },
    /// Not a whole number, or one the field's type cannot hold
    NotANumber,
    /// A number under `min`
    TooSmall { min: i128 },
    /// A number over `max`
    TooLarge { max: i128 },
    /// Not the shape of an email address (`email`)
    NotAnAddress,
    /// Not one of the values of `one_of(…)`
    NotAChoice,
    /// Fewer than `min` values under one name (`Vec<String>`)
    TooFew { min: usize },
    /// More than `max` values under one name (`Vec<String>`)
    TooMany { max: usize },
    /// A checkbox that is `required` and was not checked
    Unchecked,
    /// A reason of the site's own ([`FormState::refuse`]): its text is the one the site gave
    Site,
}

impl Reason {
    /// Hermet's wording of the reason, in English. A site that wants its own gives it with [`FormState::worded`].
    pub fn text(&self) -> String {
        match self {
            Reason::Missing => "This field is required.".to_string(),
            Reason::TooShort { min } => format!("Too short: at least {min} characters."),
            Reason::TooLong { max } => format!("Too long: at most {max} characters."),
            Reason::NotANumber => "Enter a whole number.".to_string(),
            Reason::TooSmall { min } => format!("Too small: at least {min}."),
            Reason::TooLarge { max } => format!("Too large: at most {max}."),
            Reason::NotAnAddress => "Enter an email address, like name@example.com.".to_string(),
            Reason::NotAChoice => "Choose one of the options.".to_string(),
            Reason::TooFew { min } => format!("Choose at least {min}."),
            Reason::TooMany { max } => format!("Choose at most {max}."),
            Reason::Unchecked => "Check this box to continue.".to_string(),
            Reason::Site => String::new(),
        }
    }
}

/// What a form shows: the values of its fields and, for a field that was not accepted, the reason.
///
/// One type for the empty form (`T::blank()`, the first time the page is shown) and for the form shown again
/// (`Err(state)` from `form.read::<T>()`), so a view is built one way:
///
/// ```ignore
/// ContactFormView {
///     name: state.value("name"),
///     name_invalid: state.invalid("name"),
///     name_described_by: state.described_by("name", "name-hint"),
///     name_error: state.error("name", |id, message| FieldError { id, message }),
/// }
/// ```
///
/// The component that shows a reason is the site's (`FieldError` above: one small template for the whole site), so its
/// element, its classes and its CSS are the site's.
///
/// **IDs.** The element of a field's reason gets the ID `<field>-error`, or `<form>-<field>-error` when the form has a
/// name: the one its input type declares (`#[form(id = "contact")]`), or the one this place of the page gives
/// ([`FormState::with_id`], for a form that is on a page twice). [`FormState::field_id`] and [`FormState::hint_id`]
/// give the IDs of the field and of its hint under the same name, so a template that takes all three from the state
/// never has an ID twice. [`FormState::described_by`] gives the value of the field's `aria-describedby`: the IDs the
/// template always has (a hint under the field) and, only when there is a reason, the reason's.
///
/// **A value that must not come back.** The state keeps what was sent so that the form can show it again. A field
/// marked `secret` (a password) is left out: `value` is empty for it, and its reason is kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormState {
    id: String,
    values: Vec<(String, String)>,
    reasons: Vec<Refusal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Refusal {
    field: String,
    reason: Reason,
    text: String,
}

impl FormState {
    /// The state of a form with nothing in it. `id` is the form's name in the IDs (`""` for none); `T::blank()` passes
    /// the one its type declares.
    pub fn blank(id: &str) -> Self {
        FormState {
            id: id.to_string(),
            values: Vec::new(),
            reasons: Vec::new(),
        }
    }

    /// The same state under another name in the IDs: for a form that is on one page more than once (a sign-up form at
    /// the top and at the foot). Each place gives its own name, on the blank state and on the one shown again, and the
    /// IDs of the two do not meet. `id` is lowercase letters, digits and `-`; anything else in it is left out.
    pub fn with_id(mut self, id: &str) -> Self {
        self.id = id
            .chars()
            .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
            .collect();
        self
    }

    /// The ID of the field's own element (`<input id>`, `<label for>`): the field's name, after the form's name when
    /// there is one (`contact-name`).
    pub fn field_id(&self, name: &str) -> String {
        if self.id.is_empty() {
            name.to_string()
        } else {
            format!("{}-{name}", self.id)
        }
    }

    /// The ID of the hint under the field: [`FormState::field_id`] and `-hint` (`contact-name-hint`).
    pub fn hint_id(&self, name: &str) -> String {
        format!("{}-hint", self.field_id(name))
    }

    /// The first value sent under `name`, as it was sent (not trimmed); empty when there is none.
    pub fn value(&self, name: &str) -> String {
        self.values
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    /// Every value sent under `name`, as sent (checkboxes of one name, a `<select multiple>`).
    pub fn values(&self, name: &str) -> Vec<&str> {
        self.values
            .iter()
            .filter(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// Whether any field has a reason.
    pub fn is_refused(&self) -> bool {
        !self.reasons.is_empty()
    }

    /// The reason of `name`, when it has one.
    pub fn reason(&self, name: &str) -> Option<&Reason> {
        self.reasons
            .iter()
            .find(|r| r.field == name)
            .map(|r| &r.reason)
    }

    /// The text of the reason of `name`, when it has one. `name` need not be a field: a handler can keep a reason about
    /// the whole form under a name of its own (`state.refuse("form", …)`) and show it above the fields.
    pub fn message(&self, name: &str) -> Option<&str> {
        self.reasons
            .iter()
            .find(|r| r.field == name)
            .map(|r| r.text.as_str())
    }

    /// Adds a reason of the handler's own (a name that is taken, a limit that is reached), with its text. A field keeps
    /// one reason: the first.
    pub fn refuse(&mut self, name: &str, text: impl Into<String>) {
        self.add(name, Reason::Site, text.into());
    }

    fn add(&mut self, name: &str, reason: Reason, text: String) {
        if self.reasons.iter().all(|r| r.field != name) {
            self.reasons.push(Refusal {
                field: name.to_string(),
                reason,
                text,
            });
        }
    }

    /// The same state with the site's wording: `wording` gets each field's name and reason and returns the text to
    /// show, or `None` to keep the one it has. One function for a whole site puts every reason in its language.
    pub fn worded(mut self, wording: impl Fn(&str, &Reason) -> Option<String>) -> Self {
        for r in &mut self.reasons {
            if let Some(text) = wording(&r.field, &r.reason) {
                r.text = text;
            }
        }
        self
    }

    /// `"true"` when `name` has a reason, `"false"` otherwise: the value of the field's `aria-invalid`.
    pub fn invalid(&self, name: &str) -> &'static str {
        if self.reason(name).is_some() {
            "true"
        } else {
            "false"
        }
    }

    /// The ID of the element that shows the reason of `name`: `<field>-error`, after the form's name when the input type
    /// declares one (`contact-name-error`).
    pub fn error_id(&self, name: &str) -> String {
        format!("{}-error", self.field_id(name))
    }

    /// The value of the field's `aria-describedby`: `always` (the IDs of what the template has under the field every
    /// time, a hint; `""` for none), then the ID of the reason when the field has one. Without a reason the attribute
    /// names nothing that is not on the page. For a hint whose ID is [`FormState::hint_id`], see
    /// [`FormState::described_by_hint`].
    pub fn described_by(&self, name: &str, always: &str) -> String {
        match (self.reason(name).is_some(), always.trim().is_empty()) {
            (false, _) => always.trim().to_string(),
            (true, true) => self.error_id(name),
            (true, false) => format!("{} {}", always.trim(), self.error_id(name)),
        }
    }

    /// [`FormState::described_by`] for a field whose hint has the ID [`FormState::hint_id`] gives it: the hint, then
    /// the reason when there is one.
    pub fn described_by_hint(&self, name: &str) -> String {
        self.described_by(name, &self.hint_id(name))
    }

    /// The reason of `name` as HTML: none, or one of the site's component for it. `show` gets the element's ID
    /// ([`FormState::error_id`]) and the text, and returns the component.
    pub fn error<T: EmbeddableTemplate>(
        &self,
        name: &str,
        show: impl FnOnce(String, String) -> T,
    ) -> Markup {
        Markup::each(
            self.message(name)
                .map(|text| show(self.error_id(name), text.to_string())),
        )
    }
}

/// A form's input as a type. Implemented by `#[derive(hermet::FormInput)]` on a struct with named fields:
///
/// ```ignore
/// #[derive(hermet::FormInput)]
/// #[form(id = "contact")]            // optional: the form's name in the IDs of its reasons
/// pub struct ContactInput {
///     #[field(required, max = 100)]
///     name: String,
///     #[field(required, email)]
///     email: String,
///     #[field(max = 2000)]
///     message: Option<String>,
///     #[field(min = 1, max = 10)]
///     seats: u8,
///     #[field(one_of("mail", "phone"))]
///     reply_by: String,
///     subscribe: bool,
///     #[field(max = 3)]
///     topics: Vec<String>,
///     #[field(hidden)]
///     post_id: u64,
/// }
/// ```
///
/// | Type | Reads | Rules |
/// |---|---|---|
/// | `String` | the first value, without the spaces around it, line ends as `\n` | `required`, `min`, `max` (characters), `email`, `one_of(…)`, `raw` (as sent), `secret` (not shown again), `hidden` |
/// | `Option<String>` | the same; `None` when nothing was entered | `min`, `max`, `email`, `one_of(…)`, `raw`, `secret` |
/// | `i8` … `i64`, `u8` … `u64` | a whole number; nothing entered is a reason | `min`, `max` (the value), `hidden` |
/// | `Option<` a number `>` | the same; `None` when nothing was entered | `min`, `max` |
/// | `bool` | a checkbox: `true` when the name was sent | `required` (must be checked) |
/// | `Vec<String>` | every value of the name, trimmed, without the empty ones | `required` (at least one), `min`, `max` (how many), `one_of(…)` (each) |
///
/// A password is `#[field(required, raw, secret)]`: read as sent, and left out of the [`FormState`], so the form shown
/// again for any reason has the field empty (its own reason is still under it).
///
/// `name = "…"` on any field gives the form's name of the field when it is not the Rust name (`name = "reply-by"`).
///
/// A rule other than `required` applies to what was entered: a `String` that is not `required` may be empty.
/// Every field is checked, and each field that fails gets its first reason.
///
/// A type or a rule that is not in the table, or a rule on a type that does not take it, is a compile error at that place:
///
/// ```compile_fail
/// #[derive(hermet::FormInput)]
/// struct Input {
///     #[field(required)]          // an Option is for a field that may be left empty
///     note: Option<String>,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(hermet::FormInput)]
/// struct Input {
///     #[field(email)]             // a number has no shape of an address
///     seats: u8,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(hermet::FormInput)]
/// struct Input {
///     price: f64,                 // not a type a field can be
/// }
/// ```
///
/// ```compile_fail
/// #[derive(hermet::FormInput)]
/// struct Input {
///     #[field(requird)]           // not a rule
///     name: String,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(hermet::FormInput)]
/// struct Input {
///     #[field(min = 10, max = 5)] // no value meets both
///     name: String,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(hermet::FormInput)]
/// #[field(required)]              // a rule goes on a field
/// struct Input {
///     name: String,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(hermet::FormInput)]
/// #[form(id = "a")]
/// #[form(id = "b")]               // a form has one id
/// struct Input {
///     name: String,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(hermet::FormInput)]
/// struct Input {
///     #[field(required, max = 0)] // no value meets both
///     name: String,
/// }
/// ```
///
/// ```
/// #[derive(hermet::FormInput)]
/// struct Input {
///     #[field(required, min = 2, max = 5)]
///     name: String,
/// }
/// let form = hermet::FormData::parse("name=Ada").unwrap();
/// assert_eq!(form.read::<Input>().unwrap().unwrap().name, "Ada");
/// ```
///
/// **400 or 422.** A person can correct what they typed, so a rule that is not met is a reason shown with the form
/// (`Ok(Err(state))`, for `Reject::Invalid`). A field marked `hidden` is one the page itself sends (an
/// `<input type="hidden">`): when it is missing or breaks its rules the request did not come from the form as written,
/// and `read` returns `Err(Reject::BadRequest)`.
pub trait FormInput: Sized {
    /// The form's name in the IDs of its reasons (`#[form(id = "…")]`); empty when the type declares none.
    const ID: &'static str;

    /// The form's names of the fields marked `secret`: their values are not kept in a [`FormState`].
    const SECRET: &'static [&'static str];

    /// Reads the fields in the order they are declared. Written by the derive.
    #[doc(hidden)]
    fn __hermet_read(reader: &mut FormReader<'_>) -> Option<Self>;

    /// The state of the form with nothing in it, for the first time its page is shown.
    fn blank() -> FormState {
        FormState::blank(Self::ID)
    }
}

impl FormData {
    /// Every value sent under `name`, in the order sent.
    pub fn all(&self, name: &str) -> Vec<&str> {
        self.pairs()
            .iter()
            .filter(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// Reads the body into `T` and checks its rules ([`FormInput`]).
    ///
    /// - `Ok(Ok(input))`: every rule is met.
    /// - `Ok(Err(state))`: the values as sent and the reasons, to show with `Reject::Invalid`.
    /// - `Err(Reject::BadRequest)`: a `hidden` field is missing or broken (400).
    pub fn read<T: FormInput>(&self) -> Result<Result<T, FormState>, Reject> {
        let mut reader = FormReader {
            form: self,
            state: self.state::<T>(),
            broken: false,
        };
        let input = T::__hermet_read(&mut reader);
        if reader.broken {
            return Err(Reject::BadRequest);
        }
        Ok(match input {
            Some(input) if !reader.state.is_refused() => Ok(input),
            _ => Err(reader.state),
        })
    }

    /// The state of `T`'s form with the values as sent and no reason: for a handler whose own check (one that needs the
    /// database or the session) refuses an input that met every declared rule. `state.refuse(…)` adds the reason.
    pub fn state<T: FormInput>(&self) -> FormState {
        let values = self
            .pairs()
            .iter()
            .filter(|(name, _)| !T::SECRET.contains(&name.as_str()))
            .cloned()
            .collect();
        FormState {
            id: T::ID.to_string(),
            values,
            reasons: Vec::new(),
        }
    }
}

/// The rules of a text field, as the derive writes them.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct TextRules {
    pub required: bool,
    pub min: Option<usize>,
    pub max: Option<usize>,
    pub email: bool,
    pub one_of: &'static [&'static str],
    pub raw: bool,
    pub hidden: bool,
}

/// The rules of a number field, as the derive writes them.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct NumberRules {
    pub min: Option<i128>,
    pub max: Option<i128>,
    pub hidden: bool,
}

/// The rules of a field with several values, as the derive writes them.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ListRules {
    pub required: bool,
    pub min: Option<usize>,
    pub max: Option<usize>,
    pub one_of: &'static [&'static str],
}

/// The whole numbers a field can be.
#[doc(hidden)]
pub trait FormNumber: std::str::FromStr + Copy + Into<i128> {}
impl FormNumber for i8 {}
impl FormNumber for i16 {}
impl FormNumber for i32 {}
impl FormNumber for i64 {}
impl FormNumber for u8 {}
impl FormNumber for u16 {}
impl FormNumber for u32 {}
impl FormNumber for u64 {}

/// What the derive's code reads the fields with. Each function returns `None` when the field has a reason (or broke
/// the request); the reason is kept here.
#[doc(hidden)]
pub struct FormReader<'a> {
    form: &'a FormData,
    state: FormState,
    broken: bool,
}

impl FormReader<'_> {
    /// A reason a person can correct (422), or a broken request (400) for a hidden field
    fn fail(&mut self, name: &str, hidden: bool, reason: Reason) {
        if hidden {
            self.broken = true;
        } else {
            let text = reason.text();
            self.state.add(name, reason, text);
        }
    }

    /// The text of a field after the rules; `Some(None)` when nothing was entered and nothing had to be
    fn checked_text(&mut self, name: &str, rules: &TextRules) -> Option<Option<String>> {
        let sent = self.form.get(name);
        if sent.is_none() && rules.hidden {
            self.broken = true;
            return None;
        }
        let sent = sent.unwrap_or_default();
        let value = if rules.raw {
            sent.to_string()
        } else {
            sent.trim().replace("\r\n", "\n")
        };
        if value.is_empty() {
            if rules.required {
                self.fail(name, rules.hidden, Reason::Missing);
                return None;
            }
            return Some(None);
        }
        let count = value.chars().count();
        let reason = match (rules.min, rules.max) {
            (Some(min), _) if count < min => Some(Reason::TooShort { min }),
            (_, Some(max)) if count > max => Some(Reason::TooLong { max }),
            _ if rules.email && crate::login_address(&value).is_none() => {
                Some(Reason::NotAnAddress)
            }
            _ if !rules.one_of.is_empty() && !rules.one_of.contains(&value.as_str()) => {
                Some(Reason::NotAChoice)
            }
            _ => None,
        };
        match reason {
            Some(reason) => {
                self.fail(name, rules.hidden, reason);
                None
            }
            None => Some(Some(value)),
        }
    }

    pub fn text(&mut self, name: &str, rules: &TextRules) -> Option<String> {
        self.checked_text(name, rules)
            .map(Option::unwrap_or_default)
    }

    pub fn text_opt(&mut self, name: &str, rules: &TextRules) -> Option<Option<String>> {
        self.checked_text(name, rules)
    }

    fn checked_number<T: FormNumber>(
        &mut self,
        name: &str,
        rules: &NumberRules,
        optional: bool,
    ) -> Option<Option<T>> {
        let sent = self.form.get(name);
        if sent.is_none() && rules.hidden {
            self.broken = true;
            return None;
        }
        let typed = sent.unwrap_or_default().trim();
        if typed.is_empty() {
            if optional {
                return Some(None);
            }
            self.fail(name, rules.hidden, Reason::Missing);
            return None;
        }
        // Digits with an optional sign, and nothing else: what `<input type="number">` sends for a whole number
        let digits = typed.strip_prefix(['-', '+']).unwrap_or(typed);
        let number = if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            typed.parse::<T>().ok()
        } else {
            None
        };
        let Some(number) = number else {
            self.fail(name, rules.hidden, Reason::NotANumber);
            return None;
        };
        let n: i128 = number.into();
        let reason = match (rules.min, rules.max) {
            (Some(min), _) if n < min => Some(Reason::TooSmall { min }),
            (_, Some(max)) if n > max => Some(Reason::TooLarge { max }),
            _ => None,
        };
        match reason {
            Some(reason) => {
                self.fail(name, rules.hidden, reason);
                None
            }
            None => Some(Some(number)),
        }
    }

    pub fn number<T: FormNumber>(&mut self, name: &str, rules: &NumberRules) -> Option<T> {
        self.checked_number(name, rules, false)
            .map(|n| n.expect("a number that is not optional has a value"))
    }

    pub fn number_opt<T: FormNumber>(
        &mut self,
        name: &str,
        rules: &NumberRules,
    ) -> Option<Option<T>> {
        self.checked_number(name, rules, true)
    }

    pub fn checkbox(&mut self, name: &str, required: bool) -> Option<bool> {
        let checked = self.form.get(name).is_some();
        if required && !checked {
            self.fail(name, false, Reason::Unchecked);
            return None;
        }
        Some(checked)
    }

    pub fn list(&mut self, name: &str, rules: &ListRules) -> Option<Vec<String>> {
        let values: Vec<String> = self
            .form
            .all(name)
            .into_iter()
            .map(|v| v.trim().replace("\r\n", "\n"))
            .filter(|v| !v.is_empty())
            .collect();
        let min = rules.min.unwrap_or(0).max(usize::from(rules.required));
        let reason = match rules.max {
            _ if values.len() < min => Some(Reason::TooFew { min }),
            Some(max) if values.len() > max => Some(Reason::TooMany { max }),
            _ if !rules.one_of.is_empty()
                && values.iter().any(|v| !rules.one_of.contains(&v.as_str())) =>
            {
                Some(Reason::NotAChoice)
            }
            _ => None,
        };
        match reason {
            Some(reason) => {
                self.fail(name, false, reason);
                None
            }
            None => Some(values),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Shown {
        id: String,
        message: String,
    }
    impl crate::Template for Shown {
        fn __hermet_render(&self, out: &mut String) {
            out.push_str(&format!("<p id=\"{}\">{}</p>", self.id, self.message));
        }
    }
    impl crate::Islands for Shown {}
    impl EmbeddableTemplate for Shown {}

    /// What the derive writes for `struct Contact { #[field(required, max = 5)] name: String, seats: u8 }` with
    /// `#[form(id = "contact")]` (the derive itself is tested where a site uses it: `examples/min-form`)
    #[derive(Debug, PartialEq)]
    struct Contact {
        name: String,
        seats: u8,
    }
    impl FormInput for Contact {
        const ID: &'static str = "contact";
        const SECRET: &'static [&'static str] = &[];
        fn __hermet_read(reader: &mut FormReader<'_>) -> Option<Self> {
            let name = reader.text(
                "name",
                &TextRules {
                    required: true,
                    max: Some(5),
                    ..TextRules::default()
                },
            );
            let seats = reader.number::<u8>(
                "seats",
                &NumberRules {
                    min: Some(1),
                    ..NumberRules::default()
                },
            );
            Some(Contact {
                name: name?,
                seats: seats?,
            })
        }
    }

    fn form(body: &str) -> FormData {
        FormData::parse(body).unwrap()
    }

    fn reader(form: &FormData) -> FormReader<'_> {
        FormReader {
            form,
            state: FormState::blank(""),
            broken: false,
        }
    }

    #[test]
    fn an_input_that_meets_its_rules_is_read() {
        let read = form("name=++Ada++&seats=2").read::<Contact>().unwrap();
        assert_eq!(
            read,
            Ok(Contact {
                name: "Ada".into(),
                seats: 2
            })
        );
    }

    #[test]
    fn every_field_that_fails_has_its_reason_and_the_values_stay_as_sent() {
        let state = form("name=++Lovelace&seats=0")
            .read::<Contact>()
            .unwrap()
            .unwrap_err();
        assert_eq!(state.reason("name"), Some(&Reason::TooLong { max: 5 }));
        assert_eq!(state.reason("seats"), Some(&Reason::TooSmall { min: 1 }));
        assert_eq!(state.value("name"), "  Lovelace");
        assert_eq!(state.invalid("name"), "true");
        assert_eq!(
            state.message("name"),
            Some("Too long: at most 5 characters.")
        );
        // The ID carries the form's name; aria-describedby keeps the hint and adds the reason
        assert_eq!(state.error_id("name"), "contact-name-error");
        assert_eq!(
            state.described_by("name", "name-hint"),
            "name-hint contact-name-error"
        );
        assert_eq!(state.described_by("name", ""), "contact-name-error");
        let mut html = String::new();
        crate::Template::__hermet_render(
            &state.error("name", |id, message| Shown { id, message }),
            &mut html,
        );
        assert_eq!(
            html,
            "<p id=\"contact-name-error\">Too long: at most 5 characters.</p>"
        );
    }

    #[test]
    fn a_blank_form_has_no_value_and_no_reason() {
        let state = Contact::blank();
        assert!(!state.is_refused());
        assert_eq!(
            (state.value("name"), state.invalid("name")),
            (String::new(), "false")
        );
        assert_eq!(state.described_by("name", "name-hint"), "name-hint");
        assert_eq!(state.described_by("name", ""), "");
        let mut html = String::new();
        crate::Template::__hermet_render(
            &state.error("name", |id, message| Shown { id, message }),
            &mut html,
        );
        assert_eq!(html, "");
        // Without a form name the ID is the field's alone
        assert_eq!(FormState::blank("").error_id("name"), "name-error");
        assert_eq!(
            (
                FormState::blank("").field_id("name"),
                FormState::blank("").hint_id("name")
            ),
            ("name".to_string(), "name-hint".to_string())
        );
    }

    #[test]
    fn a_form_that_is_on_a_page_twice_has_an_id_per_place() {
        // The blank form and the one shown again take the same name, and the two places never share an ID
        let (top, foot) = (
            Contact::blank().with_id("signup-top"),
            Contact::blank().with_id("signup-foot"),
        );
        assert_eq!(
            (
                top.field_id("name"),
                top.hint_id("name"),
                top.error_id("name")
            ),
            (
                "signup-top-name".to_string(),
                "signup-top-name-hint".to_string(),
                "signup-top-name-error".to_string()
            )
        );
        assert_eq!(foot.error_id("name"), "signup-foot-name-error");
        assert_eq!(top.described_by_hint("name"), "signup-top-name-hint");
        let refused = form("name=&seats=1")
            .read::<Contact>()
            .unwrap()
            .unwrap_err()
            .with_id("signup-foot");
        assert_eq!(
            refused.described_by_hint("name"),
            "signup-foot-name-hint signup-foot-name-error"
        );
        // Only what an ID is made of is kept
        assert_eq!(
            Contact::blank().with_id("Sign up\" x").field_id("name"),
            "ignupx-name"
        );
    }

    #[test]
    fn the_handler_adds_its_own_reason_and_the_site_its_wording() {
        let sent = form("name=Ada&seats=2");
        let mut state = sent.state::<Contact>();
        state.refuse("name", "This name is taken.");
        state.refuse("name", "A second reason is not kept.");
        state.refuse("form", "Too many drafts.");
        assert_eq!(
            (state.reason("name"), state.message("name")),
            (Some(&Reason::Site), Some("This name is taken."))
        );
        assert_eq!(state.message("form"), Some("Too many drafts."));
        assert_eq!(state.value("seats"), "2");

        let state = form("name=&seats=x")
            .read::<Contact>()
            .unwrap()
            .unwrap_err()
            .worded(|field, reason| match (field, reason) {
                ("name", Reason::Missing) => Some("名前を入力してください。".to_string()),
                _ => None,
            });
        assert_eq!(state.message("name"), Some("名前を入力してください。"));
        assert_eq!(state.message("seats"), Some("Enter a whole number."));
    }

    #[test]
    fn text_rules() {
        let sent = form("a=+x+&b=%E3%81%82%E3%81%84%E3%81%86&c=one%0D%0Atwo&d=+pass+&e=Ada%40Example.com&f=ada%40&g=tea&h=milk&i=++");
        let mut r = reader(&sent);
        let rules = TextRules::default();
        assert_eq!(r.text("a", &rules), Some("x".to_string()));
        // Characters, not bytes: three characters of three bytes each
        assert_eq!(
            r.text(
                "b",
                &TextRules {
                    max: Some(3),
                    ..rules
                }
            ),
            Some("あいう".to_string())
        );
        assert_eq!(
            r.text(
                "b",
                &TextRules {
                    max: Some(2),
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("b"), Some(&Reason::TooLong { max: 2 }));
        assert_eq!(
            r.text(
                "a",
                &TextRules {
                    min: Some(2),
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("a"), Some(&Reason::TooShort { min: 2 }));
        // Line ends as \n; raw keeps the text as sent
        assert_eq!(r.text("c", &rules), Some("one\ntwo".to_string()));
        assert_eq!(
            r.text("d", &TextRules { raw: true, ..rules }),
            Some(" pass ".to_string())
        );
        // An address keeps the case it was typed in; only its shape is checked
        assert_eq!(
            r.text(
                "e",
                &TextRules {
                    email: true,
                    ..rules
                }
            ),
            Some("Ada@Example.com".to_string())
        );
        assert_eq!(
            r.text(
                "f",
                &TextRules {
                    email: true,
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("f"), Some(&Reason::NotAnAddress));
        assert_eq!(
            r.text(
                "g",
                &TextRules {
                    one_of: &["tea", "coffee"],
                    ..rules
                }
            ),
            Some("tea".to_string())
        );
        assert_eq!(
            r.text(
                "h",
                &TextRules {
                    one_of: &["tea", "coffee"],
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("h"), Some(&Reason::NotAChoice));
        // Spaces alone, and a name that was not sent, are nothing entered: fine unless required
        assert_eq!(
            r.text(
                "i",
                &TextRules {
                    min: Some(5),
                    ..rules
                }
            ),
            Some(String::new())
        );
        assert_eq!(r.text_opt("i", &rules), Some(None));
        assert_eq!(r.text_opt("none", &rules), Some(None));
        assert_eq!(
            r.text(
                "i",
                &TextRules {
                    required: true,
                    ..rules
                }
            ),
            None
        );
        assert_eq!(
            r.text(
                "none",
                &TextRules {
                    required: true,
                    ..rules
                }
            ),
            None
        );
        assert_eq!(
            (r.state.reason("i"), r.state.reason("none")),
            (Some(&Reason::Missing), Some(&Reason::Missing))
        );
        assert!(!r.broken);
    }

    #[test]
    fn number_rules() {
        let sent = form("a=+12+&b=-3&c=1.5&d=300&e=&f=%EF%BC%91&g=7");
        let mut r = reader(&sent);
        let rules = NumberRules::default();
        assert_eq!(r.number::<u8>("a", &rules), Some(12));
        assert_eq!(r.number::<i32>("b", &rules), Some(-3));
        // Not a whole number, not one the type holds, not ASCII digits
        assert_eq!(r.number::<u8>("b", &rules), None);
        assert_eq!(r.number::<i32>("c", &rules), None);
        assert_eq!(r.number::<u8>("d", &rules), None);
        assert_eq!(r.number::<u8>("f", &rules), None);
        for name in ["b", "c", "d", "f"] {
            assert_eq!(r.state.reason(name), Some(&Reason::NotANumber), "{name}");
        }
        assert_eq!(r.number::<u8>("e", &rules), None);
        assert_eq!(r.state.reason("e"), Some(&Reason::Missing));
        assert_eq!(r.number_opt::<u8>("e", &rules), Some(None));
        assert_eq!(r.number_opt::<u8>("none", &rules), Some(None));
        assert_eq!(
            r.number::<u8>(
                "g",
                &NumberRules {
                    min: Some(1),
                    max: Some(7),
                    ..rules
                }
            ),
            Some(7)
        );
        let mut r = reader(&sent);
        assert_eq!(
            r.number::<u8>(
                "g",
                &NumberRules {
                    max: Some(6),
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("g"), Some(&Reason::TooLarge { max: 6 }));
        let mut r = reader(&sent);
        assert_eq!(
            r.number::<u8>(
                "g",
                &NumberRules {
                    min: Some(8),
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("g"), Some(&Reason::TooSmall { min: 8 }));
    }

    #[test]
    fn checkbox_and_list_rules() {
        let sent = form("agree=on&topic=rust&topic=++&topic=+css+&topic=html");
        let mut r = reader(&sent);
        assert_eq!(r.checkbox("agree", true), Some(true));
        assert_eq!(r.checkbox("news", false), Some(false));
        assert_eq!(r.checkbox("news", true), None);
        assert_eq!(r.state.reason("news"), Some(&Reason::Unchecked));
        let rules = ListRules::default();
        assert_eq!(
            r.list("topic", &rules),
            Some(vec![
                "rust".to_string(),
                "css".to_string(),
                "html".to_string()
            ])
        );
        assert_eq!(r.list("none", &rules), Some(Vec::new()));
        assert_eq!(
            r.list(
                "none",
                &ListRules {
                    required: true,
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("none"), Some(&Reason::TooFew { min: 1 }));
        assert_eq!(
            r.list(
                "topic",
                &ListRules {
                    max: Some(2),
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("topic"), Some(&Reason::TooMany { max: 2 }));
        let mut r = reader(&sent);
        assert_eq!(
            r.list(
                "topic",
                &ListRules {
                    one_of: &["rust", "css"],
                    ..rules
                }
            ),
            None
        );
        assert_eq!(r.state.reason("topic"), Some(&Reason::NotAChoice));
        assert_eq!(r.state.values("topic"), Vec::<&str>::new());
        assert_eq!(sent.all("topic"), vec!["rust", "  ", " css ", "html"]);
    }

    #[test]
    fn a_hidden_field_that_is_missing_or_broken_is_a_bad_request() {
        #[derive(Debug)]
        struct Review {
            id: u64,
            note: String,
        }
        impl FormInput for Review {
            const ID: &'static str = "";
            const SECRET: &'static [&'static str] = &["note"];
            fn __hermet_read(reader: &mut FormReader<'_>) -> Option<Self> {
                let id = reader.number::<u64>(
                    "id",
                    &NumberRules {
                        hidden: true,
                        ..NumberRules::default()
                    },
                );
                let note = reader.text(
                    "note",
                    &TextRules {
                        required: true,
                        ..TextRules::default()
                    },
                );
                Some(Review {
                    id: id?,
                    note: note?,
                })
            }
        }
        assert!(matches!(
            form("note=ok").read::<Review>(),
            Err(Reject::BadRequest)
        ));
        assert!(matches!(
            form("id=x&note=ok").read::<Review>(),
            Err(Reject::BadRequest)
        ));
        assert!(matches!(
            form("id=&note=ok").read::<Review>(),
            Err(Reject::BadRequest)
        ));
        // The hidden field is fine and a typed one is not: a reason, with the form
        let state = form("id=7&note=").read::<Review>().unwrap().unwrap_err();
        assert_eq!(state.reason("note"), Some(&Reason::Missing));
        // A secret field's value is not in the state, whatever was refused; the others are
        let sent = form("id=7&note=hunter2");
        let mut state = sent.state::<Review>();
        state.refuse("note", "Wrong.");
        assert_eq!(
            (
                state.value("note"),
                state.value("id"),
                state.message("note")
            ),
            (String::new(), "7".to_string(), Some("Wrong."))
        );
        assert_eq!(state.values("note"), Vec::<&str>::new());
        let read = form("id=7&note=ok").read::<Review>().unwrap().unwrap();
        assert_eq!((read.id, read.note.as_str()), (7, "ok"));
        // A hidden text: missing is broken, and so is a value outside its choices
        let sent = form("kind=other");
        let mut r = reader(&sent);
        let rules = TextRules {
            hidden: true,
            one_of: &["a", "b"],
            ..TextRules::default()
        };
        assert_eq!(r.text("kind", &rules), None);
        assert!(r.broken && !r.state.is_refused());
        let mut r = reader(&sent);
        assert_eq!(
            r.text(
                "none",
                &TextRules {
                    hidden: true,
                    ..TextRules::default()
                }
            ),
            None
        );
        assert!(r.broken);
    }
}
