//! The expression language of `shaders.properties`: custom uniforms (`uniform.float.x = ...`,
//! `variable.*`) and program conditions (`program.<name>.enabled = ...`).
//!
//! Expressions are parsed into an [`Expr`] tree; evaluating custom uniforms every frame is the
//! renderer's job. [`Expr::evaluate`] covers the scalar subset needed to decide program
//! enablement at load time.

use std::collections::BTreeSet;
use std::fmt;

/// A unary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    /// `-x`
    Neg,
    /// `!x`
    Not,
}

/// A binary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `%`
    Rem,
    /// `==`
    Eq,
    /// `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `&&`
    And,
    /// `||`
    Or,
}

/// A parsed expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// A numeric literal.
    Number(f64),
    /// `true` or `false`.
    Bool(bool),
    /// A uniform, variable or option name; may contain dots (`cameraPosition.y`).
    Ident(String),
    /// A unary operation.
    Unary {
        /// The operator.
        op: UnaryOp,
        /// The operand.
        operand: Box<Self>,
    },
    /// A binary operation.
    Binary {
        /// The operator.
        op: BinaryOp,
        /// Left operand.
        lhs: Box<Self>,
        /// Right operand.
        rhs: Box<Self>,
    },
    /// A function call, e.g. `clamp(x, 0, 1)` or `vec3(a, b, c)`.
    Call {
        /// The function name.
        name: String,
        /// The arguments.
        args: Vec<Self>,
    },
}

/// A syntax or evaluation error in an expression.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message} (at character {position})")]
pub struct ExprError {
    /// What is wrong.
    pub message: String,
    /// Character offset in the expression text.
    pub position: usize,
}

impl Expr {
    /// Parses an expression.
    ///
    /// # Errors
    ///
    /// Fails on syntax errors.
    pub fn parse(text: &str) -> Result<Self, ExprError> {
        let tokens = lex(text)?;
        let mut parser = Parser { tokens, pos: 0 };
        let expr = parser.binary(0)?;
        if let Some(tok) = parser.tokens.get(parser.pos) {
            return Err(ExprError {
                message: format!("unexpected `{}`", tok.text),
                position: tok.position,
            });
        }
        Ok(expr)
    }

    /// Every identifier the expression reads (not function names).
    #[must_use]
    pub fn identifiers(&self) -> BTreeSet<&str> {
        let mut out = BTreeSet::new();
        self.collect_identifiers(&mut out);
        out
    }

    fn collect_identifiers<'a>(&'a self, out: &mut BTreeSet<&'a str>) {
        match self {
            Self::Number(_) | Self::Bool(_) => {}
            Self::Ident(name) => {
                out.insert(name);
            }
            Self::Unary { operand, .. } => operand.collect_identifiers(out),
            Self::Binary { lhs, rhs, .. } => {
                lhs.collect_identifiers(out);
                rhs.collect_identifiers(out);
            }
            Self::Call { args, .. } => args.iter().for_each(|a| a.collect_identifiers(out)),
        }
    }

    /// Evaluates the expression as a scalar. Booleans are `1.0`/`0.0`. `lookup` resolves
    /// identifiers; `pi` is built in.
    ///
    /// # Errors
    ///
    /// Fails on unknown identifiers or functions and on vector constructors.
    pub fn evaluate(&self, lookup: &dyn Fn(&str) -> Option<f64>) -> Result<f64, ExprError> {
        let err = |message: String| ExprError {
            message,
            position: 0,
        };
        Ok(match self {
            Self::Number(v) => *v,
            Self::Bool(b) => bool_value(*b),
            Self::Ident(name) => match lookup(name) {
                Some(v) => v,
                None if name == "pi" => std::f64::consts::PI,
                None => return Err(err(format!("unknown identifier `{name}`"))),
            },
            Self::Unary { op, operand } => {
                let v = operand.evaluate(lookup)?;
                match op {
                    UnaryOp::Neg => -v,
                    UnaryOp::Not => bool_value(v == 0.0),
                }
            }
            Self::Binary { op, lhs, rhs } => {
                let a = lhs.evaluate(lookup)?;
                if *op == BinaryOp::And && a == 0.0 {
                    return Ok(0.0);
                }
                if *op == BinaryOp::Or && a != 0.0 {
                    return Ok(1.0);
                }
                let b = rhs.evaluate(lookup)?;
                match op {
                    BinaryOp::Add => a + b,
                    BinaryOp::Sub => a - b,
                    BinaryOp::Mul => a * b,
                    BinaryOp::Div => a / b,
                    BinaryOp::Rem => a % b,
                    BinaryOp::Eq => bool_value((a - b).abs() < f64::EPSILON),
                    BinaryOp::Ne => bool_value((a - b).abs() >= f64::EPSILON),
                    BinaryOp::Lt => bool_value(a < b),
                    BinaryOp::Le => bool_value(a <= b),
                    BinaryOp::Gt => bool_value(a > b),
                    BinaryOp::Ge => bool_value(a >= b),
                    BinaryOp::And | BinaryOp::Or => bool_value(b != 0.0),
                }
            }
            Self::Call { name, args } => {
                let values = args
                    .iter()
                    .map(|a| a.evaluate(lookup))
                    .collect::<Result<Vec<_>, _>>()?;
                call(name, &values).ok_or_else(|| {
                    err(format!(
                        "cannot evaluate `{name}` with {} arguments",
                        values.len()
                    ))
                })?
            }
        })
    }
}

const fn bool_value(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

fn call(name: &str, v: &[f64]) -> Option<f64> {
    Some(match (name, v) {
        ("sin", [x]) => x.sin(),
        ("cos", [x]) => x.cos(),
        ("tan", [x]) => x.tan(),
        ("asin", [x]) => x.asin(),
        ("acos", [x]) => x.acos(),
        ("atan", [x]) => x.atan(),
        ("atan2", [y, x]) => y.atan2(*x),
        ("torad", [x]) => x.to_radians(),
        ("todeg", [x]) => x.to_degrees(),
        ("min", [first, rest @ ..]) => rest.iter().fold(*first, |a, b| a.min(*b)),
        ("max", [first, rest @ ..]) => rest.iter().fold(*first, |a, b| a.max(*b)),
        ("clamp", [x, lo, hi]) => x.max(*lo).min(*hi),
        ("abs", [x]) => x.abs(),
        ("floor", [x]) => x.floor(),
        ("ceil", [x]) => x.ceil(),
        ("round", [x]) => x.round(),
        ("frac", [x]) => x.fract(),
        ("exp", [x]) => x.exp(),
        ("log", [x]) => x.ln(),
        ("pow", [x, y]) => x.powf(*y),
        ("sqrt", [x]) => x.sqrt(),
        ("signum", [x]) => {
            if *x == 0.0 {
                0.0
            } else {
                x.signum()
            }
        }
        ("fmod", [x, y]) => x.rem_euclid(*y),
        ("if", [conditions @ .., otherwise]) => {
            let (pairs, _) = conditions.as_chunks::<2>();
            pairs
                .iter()
                .find(|[condition, _]| *condition != 0.0)
                .map_or(*otherwise, |[_, value]| *value)
        }
        ("between", [x, lo, hi]) => bool_value(x >= lo && x <= hi),
        ("equals", [a, b, epsilon]) => bool_value((a - b).abs() <= *epsilon),
        ("in", [x, options @ ..]) => {
            bool_value(options.iter().any(|o| (o - x).abs() < f64::EPSILON))
        }
        _ => return None,
    })
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(v) => write!(f, "{v}"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Ident(name) => f.write_str(name),
            Self::Unary { op, operand } => {
                let op = match op {
                    UnaryOp::Neg => "-",
                    UnaryOp::Not => "!",
                };
                write!(f, "{op}({operand})")
            }
            Self::Binary { op, lhs, rhs } => {
                let op = BINARY_OPS
                    .iter()
                    .flat_map(|level| level.iter())
                    .find(|(_, o)| o == op)
                    .map_or("?", |(text, _)| text);
                write!(f, "({lhs} {op} {rhs})")
            }
            Self::Call { name, args } => {
                write!(f, "{name}(")?;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{arg}")?;
                }
                f.write_str(")")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Number(f64),
    Ident,
    Punct,
}

#[derive(Clone, Debug)]
struct Tok {
    kind: Kind,
    text: String,
    position: usize,
}

const PUNCTS: [&str; 17] = [
    "&&", "||", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "!", "(", ")", ",",
];

fn lex(text: &str) -> Result<Vec<Tok>, ExprError> {
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    while let Some(rest) = text.get(pos..) {
        let Some(c) = rest.chars().next() else { break };
        if c.is_whitespace() {
            pos = pos.saturating_add(c.len_utf8());
            continue;
        }
        let (kind, len) = if c.is_ascii_digit()
            || (c == '.' && rest.chars().nth(1).is_some_and(|d| d.is_ascii_digit()))
        {
            let mut len = 0usize;
            let mut prev = ' ';
            for ch in rest.chars() {
                let sign = matches!(ch, '+' | '-') && matches!(prev, 'e' | 'E');
                if !(ch.is_ascii_digit() || ch == '.' || matches!(ch, 'e' | 'E') || sign) {
                    break;
                }
                len = len.saturating_add(1);
                prev = ch;
            }
            let literal = rest.get(..len).unwrap_or("");
            let value = literal.parse().map_err(|_| ExprError {
                message: format!("invalid number `{literal}`"),
                position: pos,
            })?;
            (Kind::Number(value), len)
        } else if c.is_ascii_alphabetic() || c == '_' {
            let len = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.'))
                .unwrap_or(rest.len());
            (Kind::Ident, len)
        } else if let Some(p) = PUNCTS.iter().find(|p| rest.starts_with(**p)) {
            (Kind::Punct, p.len())
        } else {
            return Err(ExprError {
                message: format!("unexpected character `{c}`"),
                position: pos,
            });
        };
        tokens.push(Tok {
            kind,
            text: rest.get(..len).unwrap_or("").to_owned(),
            position: pos,
        });
        pos = pos.saturating_add(len);
    }
    Ok(tokens)
}

const BINARY_OPS: [&[(&str, BinaryOp)]; 6] = [
    &[("||", BinaryOp::Or)],
    &[("&&", BinaryOp::And)],
    &[("==", BinaryOp::Eq), ("!=", BinaryOp::Ne)],
    &[
        ("<", BinaryOp::Lt),
        ("<=", BinaryOp::Le),
        (">", BinaryOp::Gt),
        (">=", BinaryOp::Ge),
    ],
    &[("+", BinaryOp::Add), ("-", BinaryOp::Sub)],
    &[
        ("*", BinaryOp::Mul),
        ("/", BinaryOp::Div),
        ("%", BinaryOp::Rem),
    ],
];

struct Parser {
    tokens: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Result<Tok, ExprError> {
        let tok = self
            .tokens
            .get(self.pos)
            .cloned()
            .ok_or_else(|| ExprError {
                message: "unexpected end of expression".to_owned(),
                position: self
                    .tokens
                    .last()
                    .map_or(0, |t| t.position.saturating_add(t.text.len())),
            })?;
        self.pos = self.pos.saturating_add(1);
        Ok(tok)
    }

    fn expect(&mut self, punct: &str) -> Result<(), ExprError> {
        let tok = self.next()?;
        if tok.kind == Kind::Punct && tok.text == punct {
            Ok(())
        } else {
            Err(ExprError {
                message: format!("expected `{punct}`, found `{}`", tok.text),
                position: tok.position,
            })
        }
    }

    fn binary(&mut self, level: usize) -> Result<Expr, ExprError> {
        let Some(ops) = BINARY_OPS.get(level) else {
            return self.unary();
        };
        let next = level.saturating_add(1);
        let mut lhs = self.binary(next)?;
        while let Some(op) = self.peek().and_then(|t| {
            (t.kind == Kind::Punct)
                .then(|| {
                    ops.iter()
                        .find(|(text, _)| *text == t.text)
                        .map(|(_, op)| *op)
                })
                .flatten()
        }) {
            self.pos = self.pos.saturating_add(1);
            let rhs = self.binary(next)?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Expr, ExprError> {
        let tok = self.next()?;
        match (&tok.kind, tok.text.as_str()) {
            (Kind::Punct, "-") => Ok(Expr::Unary {
                op: UnaryOp::Neg,
                operand: Box::new(self.unary()?),
            }),
            (Kind::Punct, "!") => Ok(Expr::Unary {
                op: UnaryOp::Not,
                operand: Box::new(self.unary()?),
            }),
            (Kind::Punct, "+") => self.unary(),
            (Kind::Punct, "(") => {
                let inner = self.binary(0)?;
                self.expect(")")?;
                Ok(inner)
            }
            (Kind::Number(value), _) => Ok(Expr::Number(*value)),
            (Kind::Ident, "true") => Ok(Expr::Bool(true)),
            (Kind::Ident, "false") => Ok(Expr::Bool(false)),
            (Kind::Ident, name) => {
                if !self
                    .peek()
                    .is_some_and(|t| t.kind == Kind::Punct && t.text == "(")
                {
                    return Ok(Expr::Ident(name.to_owned()));
                }
                self.pos = self.pos.saturating_add(1);
                let mut args = Vec::new();
                if self
                    .peek()
                    .is_some_and(|t| t.kind == Kind::Punct && t.text == ")")
                {
                    self.pos = self.pos.saturating_add(1);
                } else {
                    loop {
                        args.push(self.binary(0)?);
                        let sep = self.next()?;
                        match sep.text.as_str() {
                            "," => {}
                            ")" => break,
                            other => {
                                return Err(ExprError {
                                    message: format!("expected `,` or `)`, found `{other}`"),
                                    position: sep.position,
                                });
                            }
                        }
                    }
                }
                Ok(Expr::Call {
                    name: name.to_owned(),
                    args,
                })
            }
            (Kind::Punct, other) => Err(ExprError {
                message: format!("unexpected `{other}`"),
                position: tok.position,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_precedence_calls_and_dotted_identifiers() {
        let expr = Expr::parse("clamp(-a.y * 20.0 + 1.25, 0.0, 1.0) > 0.5 && !b || c").unwrap();
        assert_eq!(
            expr.to_string(),
            "(((clamp(((-(a.y) * 20) + 1.25), 0, 1) > 0.5) && !(b)) || c)"
        );
        assert_eq!(
            expr.identifiers().into_iter().collect::<Vec<_>>(),
            ["a.y", "b", "c"]
        );
    }

    #[test]
    fn evaluates_scalars() {
        let expr = Expr::parse("if(x > 2, 10, x == 2, 20, 30) + max(1, 2, 3)").unwrap();
        let eval = |x: f64| expr.evaluate(&|name| (name == "x").then_some(x)).unwrap();
        assert!((eval(3.0) - 13.0).abs() < 1e-9);
        assert!((eval(2.0) - 23.0).abs() < 1e-9);
        assert!((eval(0.0) - 33.0).abs() < 1e-9);
        assert!(Expr::parse("y").unwrap().evaluate(&|_| None).is_err());
    }

    #[test]
    fn reports_syntax_errors_with_positions() {
        let error = Expr::parse("1 + (2 * 3").unwrap_err();
        assert!(error.message.contains("end of expression"), "{error}");
        assert_eq!(Expr::parse("a $ b").unwrap_err().position, 2);
    }
}
