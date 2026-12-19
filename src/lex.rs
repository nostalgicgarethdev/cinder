//! Lexer. One token of lookahead is enough for `<=`, `>=`, and `==`.

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Num(u64),
    Program,
    Account,
    Ix,
    Budget,
    Requires,
    Ensures,
    Signer,
    Mut,
    U64,
    Old,
    Require,
    Else,
    Le,
    Lt,
    Ge,
    Gt,
    EqEq,
    Eq,
    Plus,
    Minus,
    Dot,
    Comma,
    Colon,
    Semi,
    LParen,
    RParen,
    LBrace,
    RBrace,
}

#[derive(Clone, Debug)]
pub struct Spanned {
    pub tok: Tok,
    pub line: usize,
}

pub fn lex(src: &str) -> Result<Vec<Spanned>, String> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut line = 1;
    let mut out = Vec::new();
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start_line = line;
        let tok = match c {
            b'<' if bytes.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Le
            }
            b'<' => {
                i += 1;
                Tok::Lt
            }
            b'>' if bytes.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Ge
            }
            b'>' => {
                i += 1;
                Tok::Gt
            }
            b'=' if bytes.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::EqEq
            }
            b'=' => {
                i += 1;
                Tok::Eq
            }
            b'+' => {
                i += 1;
                Tok::Plus
            }
            b'-' => {
                i += 1;
                Tok::Minus
            }
            b'.' => {
                i += 1;
                Tok::Dot
            }
            b',' => {
                i += 1;
                Tok::Comma
            }
            b':' => {
                i += 1;
                Tok::Colon
            }
            b';' => {
                i += 1;
                Tok::Semi
            }
            b'(' => {
                i += 1;
                Tok::LParen
            }
            b')' => {
                i += 1;
                Tok::RParen
            }
            b'{' => {
                i += 1;
                Tok::LBrace
            }
            b'}' => {
                i += 1;
                Tok::RBrace
            }
            b'0'..=b'9' => {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let text = &src[start..i];
                let value: u128 = text
                    .parse()
                    .map_err(|_| format!("line {start_line}: bad number {text}"))?;
                if value > u64::MAX as u128 {
                    return Err(format!("line {start_line}: {text} does not fit in u64"));
                }
                Tok::Num(value as u64)
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                i += 1;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                {
                    i += 1;
                }
                let text = &src[start..i];
                keyword(text)
            }
            _ => {
                return Err(format!(
                    "line {start_line}: unexpected character '{}'",
                    c as char
                ));
            }
        };
        out.push(Spanned {
            tok,
            line: start_line,
        });
    }
    Ok(out)
}

fn keyword(text: &str) -> Tok {
    match text {
        "program" => Tok::Program,
        "account" => Tok::Account,
        "ix" => Tok::Ix,
        "budget" => Tok::Budget,
        "requires" => Tok::Requires,
        "ensures" => Tok::Ensures,
        "signer" => Tok::Signer,
        "mut" => Tok::Mut,
        "u64" => Tok::U64,
        "old" => Tok::Old,
        "require" => Tok::Require,
        "else" => Tok::Else,
        _ => Tok::Ident(text.to_string()),
    }
}
