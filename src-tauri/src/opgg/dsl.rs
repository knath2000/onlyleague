use serde_json::{Map, Value};
use std::collections::HashMap;

/// Parses OP.GG's compact class-DSL tool output into JSON.
///
/// The MCP server returns a deterministic expression such as:
/// ```text
/// class A: x,y
/// class B: n
/// A(1,B("hi"))
/// ```
/// Class declarations give the field order for each constructor.
pub fn parse(input: &str) -> Result<Value, String> {
    let mut classes: HashMap<String, Vec<String>> = HashMap::new();
    let mut expression = String::new();

    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("class ")
            && let Some((name, fields)) = rest.split_once(':')
        {
            let fields = fields
                .split(',')
                .map(str::trim)
                .filter(|field| !field.is_empty())
                .map(str::to_string)
                .collect();
            classes.insert(name.trim().to_string(), fields);
            continue;
        }
        expression.push_str(trimmed);
        expression.push(' ');
    }

    if expression.trim().is_empty() {
        return Err("empty DSL expression".to_string());
    }

    let mut parser = Parser {
        chars: expression.chars().collect(),
        pos: 0,
        classes: &classes,
    };
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.chars.len() {
        return Err(format!("trailing DSL input at position {}", parser.pos));
    }
    Ok(value)
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    classes: &'a HashMap<String, Vec<String>>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let value = self.peek();
        if value.is_some() {
            self.pos += 1;
        }
        value
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Result<Value, String> {
        self.skip_ws();
        match self.peek() {
            Some('[') => self.parse_list(),
            Some('"') => self.parse_string().map(Value::String),
            Some(c) if c == '-' || c.is_ascii_digit() => self.parse_number(),
            Some(c) if c.is_ascii_alphabetic() || c == '_' => self.parse_identifier_value(),
            Some(c) => Err(format!("unexpected character {c:?} at {}", self.pos)),
            None => Err("unexpected end of DSL".to_string()),
        }
    }

    fn parse_list(&mut self) -> Result<Value, String> {
        self.next();
        let mut values = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(']') {
                self.next();
                break;
            }
            values.push(self.parse_value()?);
            self.skip_ws();
            match self.next() {
                Some(',') => continue,
                Some(']') => break,
                other => {
                    return Err(format!(
                        "expected ',' or ']' but found {other:?} at {}",
                        self.pos
                    ));
                }
            }
        }
        Ok(Value::Array(values))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.next();
        let mut out = String::new();
        loop {
            match self.next() {
                Some('"') => break,
                Some('\\') => match self.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => return Err("unterminated string escape".to_string()),
                },
                Some(c) => out.push(c),
                None => return Err("unterminated string".to_string()),
            }
        }
        Ok(out)
    }

    fn parse_number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        if self.peek() == Some('-') {
            self.pos += 1;
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-')
        {
            self.pos += 1;
        }
        let raw: String = self.chars[start..self.pos].iter().collect();
        if let Ok(int) = raw.parse::<i64>() {
            return Ok(Value::Number(int.into()));
        }
        if let Ok(float) = raw.parse::<f64>() {
            return Ok(serde_json::Number::from_f64(float)
                .map(Value::Number)
                .unwrap_or(Value::Null));
        }
        Err(format!("invalid number {raw:?}"))
    }

    fn parse_identifier_value(&mut self) -> Result<Value, String> {
        let identifier = self.parse_identifier();
        match identifier.as_str() {
            "None" => return Ok(Value::Null),
            "True" => return Ok(Value::Bool(true)),
            "False" => return Ok(Value::Bool(false)),
            _ => {}
        }

        self.skip_ws();
        if self.peek() == Some('(') {
            let args = self.parse_arguments()?;
            if let Some(fields) = self.classes.get(&identifier) {
                let mut object = Map::new();
                for (index, value) in args.into_iter().enumerate() {
                    if let Some(field) = fields.get(index) {
                        object.insert(field.clone(), value);
                    }
                }
                Ok(Value::Object(object))
            } else {
                Ok(Value::Array(args))
            }
        } else {
            Ok(Value::String(identifier))
        }
    }

    fn parse_identifier(&mut self) -> String {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect()
    }

    fn parse_arguments(&mut self) -> Result<Vec<Value>, String> {
        self.next();
        let mut values = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(')') {
                self.next();
                break;
            }
            values.push(self.parse_value()?);
            self.skip_ws();
            match self.next() {
                Some(',') => continue,
                Some(')') => break,
                other => {
                    return Err(format!(
                        "expected ',' or ')' but found {other:?} at {}",
                        self.pos
                    ));
                }
            }
        }
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_constructors() {
        let value = parse(
            r#"class A: x,y
class B: n,m
A(1,B("hi",[1,2]))"#,
        )
        .unwrap();

        assert_eq!(value["x"], 1);
        assert_eq!(value["y"]["n"], "hi");
        assert_eq!(value["y"]["m"][1], 2);
    }

    #[test]
    fn parses_apostrophes_and_punctuation() {
        let value = parse(
            r#"class R: names
R(["Zhonya's Hourglass","Kai'Sa"])"#,
        )
        .unwrap();
        assert_eq!(value["names"][0], "Zhonya's Hourglass");
        assert_eq!(value["names"][1], "Kai'Sa");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("class A: x\nA(1,2").is_err());
    }
}
