//! `#[derive(hermet::FormInput)]`: reads a struct with named fields and the rules on them (`#[field(required, max = 100)]`)
//! and writes `impl hermet::FormInput`, which reads each field from the form with its rules.
//!
//! No syn or quote, as the rest of this crate: the struct is read token by token. A type or a rule this does not know is
//! a compile error at that token, with what can be written there.

use proc_macro::{Delimiter, Span, TokenStream, TokenTree};

pub(crate) struct Problem {
    pub msg: String,
    pub at: Span,
}

fn problem<T>(msg: impl Into<String>, at: Span) -> Result<T, Problem> {
    Err(Problem {
        msg: msg.into(),
        at,
    })
}

const TYPES: &str = "String, Option<String>, bool, Vec<String>, a whole number (i8, i16, i32, i64, u8, u16, u32, u64) or Option of one";
const NUMBERS: [&str; 8] = ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64"];

/// What a field is read as
enum Kind {
    Text,
    TextOpt,
    Number(String),
    NumberOpt(String),
    Checkbox,
    List,
}

impl Kind {
    fn of(ty: &str) -> Option<Kind> {
        let number = |t: &str| NUMBERS.contains(&t).then(|| t.to_string());
        Some(match ty {
            "String" => Kind::Text,
            "Option<String>" => Kind::TextOpt,
            "bool" => Kind::Checkbox,
            "Vec<String>" => Kind::List,
            _ => match ty.strip_prefix("Option<").and_then(|t| t.strip_suffix('>')) {
                Some(inner) => Kind::NumberOpt(number(inner)?),
                None => Kind::Number(number(ty)?),
            },
        })
    }

    /// The rules this kind takes, for the message when another is written
    fn rules(&self) -> &'static [&'static str] {
        match self {
            Kind::Text => &[
                "required", "min", "max", "email", "one_of", "raw", "secret", "hidden", "name",
            ],
            Kind::TextOpt => &["min", "max", "email", "one_of", "raw", "secret", "name"],
            Kind::Number(_) => &["min", "max", "hidden", "name"],
            Kind::NumberOpt(_) => &["min", "max", "name"],
            Kind::Checkbox => &["required", "name"],
            Kind::List => &["required", "min", "max", "one_of", "name"],
        }
    }
}

#[derive(Default)]
struct Rules {
    required: bool,
    email: bool,
    raw: bool,
    secret: bool,
    hidden: bool,
    min: Option<i128>,
    max: Option<i128>,
    one_of: Vec<String>,
    name: Option<String>,
}

struct Field {
    ident: String,
    kind: Kind,
    rules: Rules,
}

/// The text of a plain string literal (no escapes)
fn string(token: Option<&TokenTree>, what: &str, at: Span) -> Result<String, Problem> {
    let Some(TokenTree::Literal(lit)) = token else {
        return problem(
            format!("{what} is a string, as in \"reply-by\""),
            token.map_or(at, |t| t.span()),
        );
    };
    let s = lit.to_string();
    if !(s.starts_with('"') && s.ends_with('"') && s.len() > 2) || s.contains('\\') {
        return problem(
            format!("{what} is a plain string that is not empty, as in \"reply-by\" (no escapes)"),
            lit.span(),
        );
    }
    Ok(s[1..s.len() - 1].to_string())
}

/// The rules inside `#[field( … )]`
fn read_rules(
    group: &proc_macro::Group,
    rules: &mut Rules,
    seen: &mut Vec<(String, Span)>,
) -> Result<(), Problem> {
    const KNOWN: &str = "the rules are required, min = N, max = N, email, one_of(\"a\", \"b\"), raw, secret, hidden and name = \"…\"";
    let mut tokens = group.stream().into_iter().peekable();
    while let Some(token) = tokens.next() {
        let TokenTree::Ident(rule) = &token else {
            return problem(format!("a rule is expected here: {KNOWN}"), token.span());
        };
        let name = rule.to_string();
        if seen.iter().any(|(n, _)| *n == name) {
            return problem(format!("the rule {name} is written twice"), rule.span());
        }
        seen.push((name.clone(), rule.span()));
        match name.as_str() {
            "required" => rules.required = true,
            "email" => rules.email = true,
            "raw" => rules.raw = true,
            "secret" => rules.secret = true,
            "hidden" => rules.hidden = true,
            "min" | "max" | "name" => {
                match tokens.next() {
                    Some(TokenTree::Punct(p)) if p.as_char() == '=' => {}
                    other => {
                        return problem(
                            format!("{name} takes a value: {name} = …"),
                            other.map_or(rule.span(), |t| t.span()),
                        )
                    }
                }
                if name == "name" {
                    let value = tokens.next();
                    let text = string(value.as_ref(), "the form's name of the field", rule.span())?;
                    // The name is part of the ID of the field's reason, and an ID holds no space
                    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
                        return problem("the form's name of a field has no spaces: it is part of the ID of the field's reason", value.map_or(rule.span(), |t| t.span()));
                    }
                    rules.name = Some(text);
                } else {
                    let mut negative = false;
                    let mut value = tokens.next();
                    if let Some(TokenTree::Punct(p)) = &value {
                        if p.as_char() == '-' {
                            negative = true;
                            value = tokens.next();
                        }
                    }
                    let at = value.as_ref().map_or(rule.span(), |t| t.span());
                    let number = match &value {
                        Some(TokenTree::Literal(lit)) => {
                            lit.to_string().replace('_', "").parse::<i128>().ok()
                        }
                        _ => None,
                    };
                    let Some(number) = number else {
                        return problem(format!("{name} takes a whole number: {name} = 100"), at);
                    };
                    let number = if negative { -number } else { number };
                    if name == "min" {
                        rules.min = Some(number);
                    } else {
                        rules.max = Some(number);
                    }
                }
            }
            "one_of" => {
                let inner = match tokens.next() {
                    Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => g,
                    other => return problem(
                        "one_of takes the values the field may have: one_of(\"mail\", \"phone\")",
                        other.map_or(rule.span(), |t| t.span()),
                    ),
                };
                let mut values = inner.stream().into_iter();
                while let Some(value) = values.next() {
                    let text = string(Some(&value), "a value of one_of", inner.span())?;
                    if rules.one_of.contains(&text) {
                        return problem(
                            format!("the value \"{text}\" is written twice"),
                            value.span(),
                        );
                    }
                    rules.one_of.push(text);
                    match values.next() {
                        None => break,
                        Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
                        Some(other) => {
                            return problem(
                                "the values of one_of are separated by commas",
                                other.span(),
                            )
                        }
                    }
                }
                if rules.one_of.is_empty() {
                    return problem("one_of() names no value: write the values the field may have, as in one_of(\"mail\", \"phone\")", inner.span());
                }
            }
            _ => return problem(format!("{name} is not a rule: {KNOWN}"), rule.span()),
        }
        match tokens.next() {
            None => break,
            Some(TokenTree::Punct(p)) if p.as_char() == ',' => {}
            Some(other) => return problem("rules are separated by commas", other.span()),
        }
    }
    Ok(())
}

/// The attributes before an item or a field: `#[name( … )]` groups whose name is `wanted` are returned, the others
/// (doc comments, `#[allow]`) are passed over
fn attributes(
    tokens: &mut std::iter::Peekable<proc_macro::token_stream::IntoIter>,
    wanted: &str,
) -> Result<Vec<proc_macro::Group>, Problem> {
    // The derive's other attribute, written at the wrong place: said, not passed over
    let (other, place) = if wanted == "form" {
        (
            "field",
            "#[field( … )] goes on a field of the struct, not on the struct",
        )
    } else {
        ("form", "#[form( … )] goes on the struct, not on a field")
    };
    let mut found = Vec::new();
    while matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '#') {
        tokens.next();
        let Some(TokenTree::Group(attribute)) = tokens.next() else {
            continue;
        };
        let mut inner = attribute.stream().into_iter();
        match (inner.next(), inner.next()) {
            (Some(TokenTree::Ident(name)), Some(TokenTree::Group(args)))
                if name.to_string() == wanted && args.delimiter() == Delimiter::Parenthesis =>
            {
                found.push(args)
            }
            (Some(TokenTree::Ident(name)), rest) if name.to_string() == wanted => {
                return problem(
                    format!("#[{wanted}( … )] takes its settings in parentheses"),
                    rest.map_or(name.span(), |t| t.span()),
                );
            }
            (Some(TokenTree::Ident(name)), _) if name.to_string() == other => {
                return problem(place, name.span())
            }
            _ => {}
        }
    }
    Ok(found)
}

/// `pub`, `pub(crate)`: passed over
fn visibility(tokens: &mut std::iter::Peekable<proc_macro::token_stream::IntoIter>) {
    if matches!(tokens.peek(), Some(TokenTree::Ident(i)) if i.to_string() == "pub") {
        tokens.next();
        if matches!(tokens.peek(), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis)
        {
            tokens.next();
        }
    }
}

/// `#[form(id = "contact")]` on the struct
fn form_id(groups: &[proc_macro::Group]) -> Result<String, Problem> {
    const USAGE: &str = "#[form(id = \"contact\")] names the form in the IDs of its reasons (contact-name-error): lowercase letters, digits and -";
    let mut id = String::new();
    if let Some(second) = groups.get(1) {
        return problem(
            "#[form( … )] is written twice: a form has one id",
            second.span(),
        );
    }
    for group in groups {
        let mut tokens = group.stream().into_iter();
        match (tokens.next(), tokens.next()) {
            (Some(TokenTree::Ident(key)), Some(TokenTree::Punct(eq)))
                if key.to_string() == "id" && eq.as_char() == '=' => {}
            (first, _) => return problem(USAGE, first.map_or(group.span(), |t| t.span())),
        }
        let value = tokens.next();
        id = string(value.as_ref(), "the form's id", group.span())?;
        let ok = id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && id.as_bytes()[0].is_ascii_lowercase();
        if !ok || tokens.next().is_some() {
            return problem(USAGE, value.map_or(group.span(), |t| t.span()));
        }
    }
    Ok(id)
}

pub(crate) fn expand(input: TokenStream) -> Result<String, Problem> {
    const SHAPE: &str = "#[derive(hermet::FormInput)] is for a struct with named fields, one per field of the form: struct ContactInput { #[field(required, max = 100)] name: String }";
    let mut tokens = input.into_iter().peekable();
    let id = form_id(&attributes(&mut tokens, "form")?)?;
    visibility(&mut tokens);
    match tokens.next() {
        Some(TokenTree::Ident(kw)) if kw.to_string() == "struct" => {}
        other => return problem(SHAPE, other.map_or(Span::call_site(), |t| t.span())),
    }
    let Some(TokenTree::Ident(ty)) = tokens.next() else {
        return problem(SHAPE, Span::call_site());
    };
    let body = match tokens.next() {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => g,
        Some(TokenTree::Punct(p)) if p.as_char() == '<' => return problem("a form's input type takes no type parameter and no lifetime: its fields own what was sent", p.span()),
        other => return problem(SHAPE, other.map_or(ty.span(), |t| t.span())),
    };

    let mut fields: Vec<Field> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut tokens = body.stream().into_iter().peekable();
    while tokens.peek().is_some() {
        let groups = attributes(&mut tokens, "field")?;
        visibility(&mut tokens);
        let Some(TokenTree::Ident(ident)) = tokens.next() else {
            return problem(SHAPE, body.span());
        };
        match tokens.next() {
            Some(TokenTree::Punct(p)) if p.as_char() == ':' => {}
            other => return problem(SHAPE, other.map_or(ident.span(), |t| t.span())),
        }
        // The type: up to the comma that ends the field (one inside < > does not)
        let (mut text, mut depth, mut at) = (String::new(), 0i32, ident.span());
        for token in tokens.by_ref() {
            if let TokenTree::Punct(p) = &token {
                match p.as_char() {
                    ',' if depth == 0 => break,
                    '<' => depth += 1,
                    '>' => depth -= 1,
                    _ => {}
                }
            }
            if text.is_empty() {
                at = token.span();
            }
            text.push_str(&token.to_string());
        }
        let text: String = text.split_whitespace().collect();
        let Some(kind) = Kind::of(&text) else {
            return problem(
                format!("a field of a form's input is {TYPES}; {text} is none of them"),
                at,
            );
        };

        let (mut rules, mut seen) = (Rules::default(), Vec::new());
        for group in &groups {
            read_rules(group, &mut rules, &mut seen)?;
        }
        if let Some((rule, span)) = seen
            .iter()
            .find(|(rule, _)| !kind.rules().contains(&rule.as_str()))
        {
            let hint = match (rule.as_str(), &kind) {
                ("required", Kind::TextOpt) => {
                    " (an Option is for a field that may be left empty: use String with required)"
                }
                ("required", Kind::Number(_)) => {
                    " (a number that is not an Option is always required)"
                }
                ("required", Kind::NumberOpt(_)) => {
                    " (an Option is for a field that may be left empty: use the number type itself)"
                }
                ("hidden", Kind::TextOpt | Kind::NumberOpt(_)) => {
                    " (a hidden field is always sent: use the type itself, not an Option)"
                }
                _ => "",
            };
            return problem(
                format!(
                    "the rule {rule} does not apply to {text}: it takes {}{hint}",
                    kind.rules().join(", ")
                ),
                *span,
            );
        }
        let first = seen.first().map_or(ident.span(), |(_, span)| *span);
        if let (Some(min), Some(max)) = (rules.min, rules.max) {
            if min > max {
                return problem(
                    format!("min = {min} is over max = {max}: no value meets both"),
                    first,
                );
            }
        }
        if !matches!(kind, Kind::Number(_) | Kind::NumberOpt(_))
            && (rules.min.is_some_and(|n| n < 0) || rules.max.is_some_and(|n| n < 0))
        {
            return problem(
                "min and max count characters (or values, for Vec<String>): they are not negative",
                first,
            );
        }
        if rules.required && rules.max == Some(0) {
            return problem("required with max = 0: no value meets both", first);
        }
        if rules.raw && rules.email {
            return problem(
                "raw and email do not go together: an address is read without the spaces around it",
                first,
            );
        }
        let name = rules
            .name
            .clone()
            .unwrap_or_else(|| ident.to_string().trim_start_matches("r#").to_string());
        if names.contains(&name) {
            return problem(
                format!("two fields read the form's \"{name}\""),
                ident.span(),
            );
        }
        names.push(name);
        fields.push(Field {
            ident: ident.to_string(),
            kind,
            rules,
        });
    }
    if fields.is_empty() {
        return problem(SHAPE, body.span());
    }

    let option = |n: Option<i128>, suffix: &str| {
        n.map_or("::core::option::Option::None".to_string(), |n| {
            format!("::core::option::Option::Some({n}{suffix})")
        })
    };
    let secret: Vec<String> = fields
        .iter()
        .zip(&names)
        .filter(|(field, _)| field.rules.secret)
        .map(|(_, name)| format!("{name:?}"))
        .collect();
    let secret = secret.join(", ");
    let mut reads = String::new();
    let mut build = String::new();
    for (i, (field, name)) in fields.iter().zip(&names).enumerate() {
        let r = &field.rules;
        let one_of: Vec<String> = r.one_of.iter().map(|v| format!("{v:?}")).collect();
        let one_of = format!("&[{}]", one_of.join(", "));
        let (min, max) = (option(r.min, "usize"), option(r.max, "usize"));
        let text_rules = format!("&::hermet::TextRules {{ required: {}, min: {min}, max: {max}, email: {}, one_of: {one_of}, raw: {}, hidden: {} }}", r.required, r.email, r.raw, r.hidden);
        let number_rules = format!(
            "&::hermet::NumberRules {{ min: {}, max: {}, hidden: {} }}",
            option(r.min, "i128"),
            option(r.max, "i128"),
            r.hidden
        );
        let call = match &field.kind {
            Kind::Text => format!("reader.text({name:?}, {text_rules})"),
            Kind::TextOpt => format!("reader.text_opt({name:?}, {text_rules})"),
            Kind::Number(t) => format!("reader.number::<{t}>({name:?}, {number_rules})"),
            Kind::NumberOpt(t) => format!("reader.number_opt::<{t}>({name:?}, {number_rules})"),
            Kind::Checkbox => format!("reader.checkbox({name:?}, {})", r.required),
            Kind::List => format!("reader.list({name:?}, &::hermet::ListRules {{ required: {}, min: {min}, max: {max}, one_of: {one_of} }})", r.required),
        };
        // Every field is read before any is taken, so that each one that fails gets its reason
        reads.push_str(&format!("let __hermet_field_{i} = {call};\n"));
        build.push_str(&format!("{}: __hermet_field_{i}?, ", field.ident));
    }
    Ok(format!(
        "impl ::hermet::FormInput for {ty} {{\n\
         const ID: &'static str = {id:?};\n\
         const SECRET: &'static [&'static str] = &[{secret}];\n\
         fn __hermet_read(reader: &mut ::hermet::FormReader<'_>) -> ::core::option::Option<Self> {{\n\
         {reads}::core::option::Option::Some(Self {{ {build}}})\n\
         }}\n\
         }}"
    ))
}
