//! Windows Installer's SQL, as DLL custom actions query their package
//! through `MsiDatabaseOpenView` (#667): `SELECT` columns (or `*`) `FROM`
//! one or more tables, with an optional `WHERE` (comparisons `=`, `<>`,
//! `<`, `>`, `<=`, `>=`, `IS [NOT] NULL`, joined by `AND`, `OR` and
//! parentheses; operands are columns, `'strings'`, integers and `?`
//! parameters, filled from the record `MsiViewExecute` is given) and
//! `ORDER BY`. Names may be in backquotes and qualified by their table
//! (`` `Feature`.`Level` ``).
//!
//! A view of the session's database reads it: nothing is changed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    api::Field,
    db::{Column, Database, Value},
};

/// ERROR_BAD_QUERY_SYNTAX: what `MsiDatabaseOpenView` returns for a query
/// it cannot read, or one of a table the package does not have.
pub const ERROR_BAD_QUERY_SYNTAX: u32 = 1615;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    /// A name in backquotes (never a keyword).
    Quoted(String),
    Text(String),
    Number(i32),
    Symbol(&'static str),
}

fn tokens(sql: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '`' || c == '\'' {
            let end = chars[i + 1..].iter().position(|&d| d == c)? + i + 1;
            let text: String = chars[i + 1..end].iter().collect();
            out.push(if c == '`' { Token::Quoted(text) } else { Token::Text(text) });
            i = end + 1;
            continue;
        }
        let negative = c == '-' && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if c.is_ascii_digit() || negative {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Token::Number(text.parse().ok()?));
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Token::Word(chars[start..i].iter().collect()));
            continue;
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        let symbol = ["<>", "<=", ">=", "!="].into_iter().find(|s| *s == two);
        if let Some(symbol) = symbol {
            out.push(Token::Symbol(if symbol == "!=" { "<>" } else { symbol }));
            i += 2;
            continue;
        }
        let symbol = ["=", "<", ">", ",", "(", ")", "*", "?", "."].into_iter().find(|s| s.starts_with(c))?;
        out.push(Token::Symbol(symbol));
        i += 1;
    }
    Some(out)
}

/// A column a query names: its table (when it says) and name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub table: Option<String>,
    pub column: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Operand {
    Column(Name),
    Text(String),
    Number(i32),
    /// The `n`th `?`, from 0.
    Parameter(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compare {
    Equal,
    NotEqual,
    Less,
    Greater,
    LessEqual,
    GreaterEqual,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expr {
    Compare(Operand, Compare, Operand),
    IsNull(Operand, bool),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
}

/// A `SELECT` query, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Select {
    pub distinct: bool,
    /// None: `*`.
    pub columns: Option<Vec<Name>>,
    pub tables: Vec<String>,
    filter: Option<Expr>,
    order: Vec<Name>,
    /// How many `?` it has.
    pub parameters: usize,
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    parameters: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn keyword(&mut self, word: &str) -> bool {
        if matches!(self.peek(), Some(Token::Word(w)) if w.eq_ignore_ascii_case(word)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn symbol(&mut self, symbol: &str) -> bool {
        if matches!(self.peek(), Some(Token::Symbol(s)) if *s == symbol) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn identifier(&mut self) -> Option<String> {
        const RESERVED: [&str; 11] = ["SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "ORDER", "BY", "IS", "NULL", "DISTINCT"];
        match self.next()? {
            Token::Quoted(name) => Some(name),
            Token::Word(word) if !RESERVED.iter().any(|r| r.eq_ignore_ascii_case(&word)) => Some(word),
            _ => None,
        }
    }

    fn name(&mut self) -> Option<Name> {
        let first = self.identifier()?;
        if self.symbol(".") {
            let column = self.identifier()?;
            Some(Name { table: Some(first), column })
        } else {
            Some(Name { table: None, column: first })
        }
    }

    fn names(&mut self) -> Option<Vec<Name>> {
        let mut names = vec![self.name()?];
        while self.symbol(",") {
            names.push(self.name()?);
        }
        Some(names)
    }

    fn operand(&mut self) -> Option<Operand> {
        match self.peek()?.clone() {
            Token::Text(text) => {
                self.at += 1;
                Some(Operand::Text(text))
            }
            Token::Number(number) => {
                self.at += 1;
                Some(Operand::Number(number))
            }
            Token::Symbol("?") => {
                self.at += 1;
                self.parameters += 1;
                Some(Operand::Parameter(self.parameters - 1))
            }
            _ => self.name().map(Operand::Column),
        }
    }

    fn primary(&mut self) -> Option<Expr> {
        if self.keyword("NOT") {
            return Some(Expr::Not(Box::new(self.primary()?)));
        }
        if self.symbol("(") {
            let inner = self.or()?;
            return self.symbol(")").then_some(inner);
        }
        let left = self.operand()?;
        if self.keyword("IS") {
            let not = self.keyword("NOT");
            return self.keyword("NULL").then_some(Expr::IsNull(left, !not));
        }
        let compare = match self.next()? {
            Token::Symbol("=") => Compare::Equal,
            Token::Symbol("<>") => Compare::NotEqual,
            Token::Symbol("<") => Compare::Less,
            Token::Symbol(">") => Compare::Greater,
            Token::Symbol("<=") => Compare::LessEqual,
            Token::Symbol(">=") => Compare::GreaterEqual,
            _ => return None,
        };
        let right = self.operand()?;
        Some(Expr::Compare(left, compare, right))
    }

    fn and(&mut self) -> Option<Expr> {
        let mut left = self.primary()?;
        while self.keyword("AND") {
            left = Expr::And(Box::new(left), Box::new(self.primary()?));
        }
        Some(left)
    }

    fn or(&mut self) -> Option<Expr> {
        let mut left = self.and()?;
        while self.keyword("OR") {
            left = Expr::Or(Box::new(left), Box::new(self.and()?));
        }
        Some(left)
    }
}

/// Read a query; `None` for one that is no `SELECT` OTW reads.
pub fn parse(sql: &str) -> Option<Select> {
    let mut p = Parser { tokens: tokens(sql)?, at: 0, parameters: 0 };
    if !p.keyword("SELECT") {
        return None;
    }
    let distinct = p.keyword("DISTINCT");
    let columns = if p.symbol("*") { None } else { Some(p.names()?) };
    if !p.keyword("FROM") {
        return None;
    }
    let mut tables = vec![p.identifier()?];
    while p.symbol(",") {
        tables.push(p.identifier()?);
    }
    let filter = if p.keyword("WHERE") { Some(p.or()?) } else { None };
    let order = if p.keyword("ORDER") {
        if !p.keyword("BY") {
            return None;
        }
        p.names()?
    } else {
        Vec::new()
    };
    (p.at == p.tokens.len()).then_some(Select { distinct, columns, tables, filter, order, parameters: p.parameters })
}

/// A column of a view: its name and its type as `MsiViewGetColumnInfo`
/// gives it (`s72`, `I2`, `L255`, `V0`: the kind, upper case when it may
/// be null, and its width).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub kind: String,
}

fn column_type(column: &Column) -> String {
    let letter = if column.is_binary() {
        'v'
    } else if column.is_string() {
        if column.kind & 0x0200 != 0 { 'l' } else { 's' }
    } else {
        'i'
    };
    let width = if column.is_binary() {
        0
    } else if column.is_string() {
        column.kind & 0xFF
    } else if column.kind & 0xFF <= 2 {
        2
    } else {
        4
    };
    let letter = if column.nullable() { letter.to_ascii_uppercase() } else { letter };
    format!("{letter}{width}")
}

/// What a view's query comes to: its columns and its rows (a field per
/// column).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    pub columns: Vec<ColumnInfo>,
    pub rows: Vec<Vec<Field>>,
}

fn field(value: &Value) -> Field {
    match value {
        Value::Int(number) => Field::Int(*number),
        Value::Str(text) if !text.is_empty() => Field::Str(text.clone()),
        // (A stream's data is not given to a view's records.)
        _ => Field::Null,
    }
}

/// Where a named column is: its table (by index among the query's) and
/// its column there.
fn locate(db: &Database, tables: &[String], name: &Name) -> Option<(usize, usize)> {
    tables.iter().enumerate().find_map(|(at, table)| {
        if name.table.as_ref().is_some_and(|wanted| wanted != table) {
            return None;
        }
        db.table(table)?.column(&name.column).map(|column| (at, column))
    })
}

#[derive(Clone, Debug)]
enum Bound {
    Column(usize, usize),
    Value(Field),
}

#[derive(Clone, Debug)]
enum Plan {
    Compare(Bound, Compare, Bound),
    IsNull(Bound, bool),
    And(Box<Plan>, Box<Plan>),
    Or(Box<Plan>, Box<Plan>),
    Not(Box<Plan>),
}

fn bind(db: &Database, tables: &[String], operand: &Operand, parameters: &[Field]) -> Option<Bound> {
    Some(match operand {
        Operand::Column(name) => {
            let (table, column) = locate(db, tables, name)?;
            Bound::Column(table, column)
        }
        Operand::Text(text) if text.is_empty() => Bound::Value(Field::Null),
        Operand::Text(text) => Bound::Value(Field::Str(text.clone())),
        Operand::Number(number) => Bound::Value(Field::Int(*number)),
        Operand::Parameter(n) => Bound::Value(match parameters.get(*n) {
            Some(Field::Str(text)) if text.is_empty() => Field::Null,
            Some(value) => value.clone(),
            None => Field::Null,
        }),
    })
}

fn plan(db: &Database, tables: &[String], expr: &Expr, parameters: &[Field]) -> Option<Plan> {
    Some(match expr {
        Expr::Compare(left, compare, right) => Plan::Compare(bind(db, tables, left, parameters)?, *compare, bind(db, tables, right, parameters)?),
        Expr::IsNull(operand, null) => Plan::IsNull(bind(db, tables, operand, parameters)?, *null),
        Expr::And(a, b) => Plan::And(Box::new(plan(db, tables, a, parameters)?), Box::new(plan(db, tables, b, parameters)?)),
        Expr::Or(a, b) => Plan::Or(Box::new(plan(db, tables, a, parameters)?), Box::new(plan(db, tables, b, parameters)?)),
        Expr::Not(a) => Plan::Not(Box::new(plan(db, tables, a, parameters)?)),
    })
}

fn value(bound: &Bound, row: &[&[Value]]) -> Field {
    match bound {
        Bound::Column(table, column) => row.get(*table).and_then(|cells| cells.get(*column)).map(field).unwrap_or(Field::Null),
        Bound::Value(value) => value.clone(),
    }
}

/// Two fields compared, as Windows Installer compares them: a NULL is
/// equal to nothing but a NULL (and less than nothing); integers as
/// integers; a string and an integer as the integer's text.
fn order(a: &Field, b: &Field) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Field::Null, _) | (_, Field::Null) => None,
        (Field::Int(a), Field::Int(b)) => Some(a.cmp(b)),
        (Field::Str(a), Field::Str(b)) => Some(a.cmp(b)),
        (Field::Int(a), Field::Str(b)) => Some(match b.trim().parse::<i32>() {
            Ok(b) => a.cmp(&b),
            Err(_) => a.to_string().as_str().cmp(b.as_str()),
        }),
        (Field::Str(_), Field::Int(_)) => order(b, a).map(std::cmp::Ordering::reverse),
    }
}

fn holds(plan: &Plan, row: &[&[Value]]) -> bool {
    match plan {
        Plan::Compare(left, compare, right) => {
            let (a, b) = (value(left, row), value(right, row));
            if matches!((&a, &b, compare), (Field::Null, Field::Null, Compare::Equal)) {
                return true;
            }
            if *compare == Compare::NotEqual && (a == Field::Null) != (b == Field::Null) {
                return true;
            }
            let Some(ordering) = order(&a, &b) else { return false };
            match compare {
                Compare::Equal => ordering.is_eq(),
                Compare::NotEqual => ordering.is_ne(),
                Compare::Less => ordering.is_lt(),
                Compare::Greater => ordering.is_gt(),
                Compare::LessEqual => ordering.is_le(),
                Compare::GreaterEqual => ordering.is_ge(),
            }
        }
        Plan::IsNull(operand, null) => (value(operand, row) == Field::Null) == *null,
        Plan::And(a, b) => holds(a, row) && holds(b, row),
        Plan::Or(a, b) => holds(a, row) || holds(b, row),
        Plan::Not(a) => !holds(a, row),
    }
}

/// Whether `query` can be run on `db`: ERROR_BAD_QUERY_SYNTAX when it is
/// no query OTW reads or names a table or column the package lacks.
pub fn check(db: &Database, query: &str) -> Result<Select, u32> {
    let select = parse(query).ok_or(ERROR_BAD_QUERY_SYNTAX)?;
    if select.tables.iter().any(|table| db.table(table).is_none()) {
        return Err(ERROR_BAD_QUERY_SYNTAX);
    }
    let named = select.columns.iter().flatten().chain(select.order.iter());
    for name in named {
        locate(db, &select.tables, name).ok_or(ERROR_BAD_QUERY_SYNTAX)?;
    }
    if let Some(filter) = &select.filter {
        plan(db, &select.tables, filter, &[]).ok_or(ERROR_BAD_QUERY_SYNTAX)?;
    }
    Ok(select)
}

/// Run `query` on `db` with `parameters` (the `?`s', in order).
pub fn run(db: &Database, query: &str, parameters: &[Field]) -> Result<Rows, u32> {
    let select = check(db, query)?;
    let tables: Vec<&super::db::Table> = select.tables.iter().filter_map(|name| db.table(name)).collect();
    let wanted: Vec<(usize, usize)> = match &select.columns {
        Some(names) => names.iter().filter_map(|name| locate(db, &select.tables, name)).collect(),
        None => tables.iter().enumerate().flat_map(|(at, table)| (0..table.columns.len()).map(move |column| (at, column))).collect(),
    };
    let columns = wanted
        .iter()
        .map(|&(table, column)| {
            let column = &tables[table].columns[column];
            ColumnInfo { name: column.name.clone(), kind: column_type(column) }
        })
        .collect();
    let filter = match &select.filter {
        Some(filter) => Some(plan(db, &select.tables, filter, parameters).ok_or(ERROR_BAD_QUERY_SYNTAX)?),
        None => None,
    };
    let sort: Vec<(usize, usize)> = select.order.iter().filter_map(|name| locate(db, &select.tables, name)).collect();
    // Each combination of the tables' rows, the first table's slowest.
    let mut found: Vec<(Vec<Field>, Vec<Field>)> = Vec::new();
    let mut at = vec![0usize; tables.len()];
    if tables.iter().all(|table| !table.rows.is_empty()) {
        'rows: loop {
            let row: Vec<&[Value]> = at.iter().enumerate().map(|(t, &r)| tables[t].rows[r].as_slice()).collect();
            if filter.as_ref().is_none_or(|plan| holds(plan, &row)) {
                let cells = wanted.iter().map(|&(t, c)| row[t].get(c).map(field).unwrap_or(Field::Null)).collect();
                let key = sort.iter().map(|&(t, c)| row[t].get(c).map(field).unwrap_or(Field::Null)).collect();
                found.push((key, cells));
            }
            let mut t = tables.len();
            loop {
                if t == 0 {
                    break 'rows;
                }
                t -= 1;
                at[t] += 1;
                if at[t] < tables[t].rows.len() {
                    break;
                }
                at[t] = 0;
            }
        }
    }
    if !sort.is_empty() {
        // NULLs first.
        found.sort_by(|(a, _), (b, _)| {
            a.iter()
                .zip(b)
                .map(|(a, b)| match (a, b) {
                    (Field::Null, Field::Null) => std::cmp::Ordering::Equal,
                    (Field::Null, _) => std::cmp::Ordering::Less,
                    (_, Field::Null) => std::cmp::Ordering::Greater,
                    _ => order(a, b).unwrap_or(std::cmp::Ordering::Equal),
                })
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    let mut rows: Vec<Vec<Field>> = found.into_iter().map(|(_, cells)| cells).collect();
    if select.distinct {
        let mut seen: Vec<Vec<Field>> = Vec::new();
        rows.retain(|row| {
            if seen.contains(row) {
                false
            } else {
                seen.push(row.clone());
                true
            }
        });
    }
    Ok(Rows { columns, rows })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::msi::db::{build, int_column, string_column};

    fn s(text: &str) -> Value {
        Value::Str(text.into())
    }

    fn database() -> Database {
        let feature = vec![
            string_column("Feature", true, false),
            string_column("Feature_Parent", false, true),
            string_column("Title", false, true),
            int_column("Display", 2, false, true),
            int_column("Level", 2, false, false),
        ];
        let rows = vec![
            vec![s("gm_Root"), Value::Null, s("LibreOffice"), Value::Int(1), Value::Int(1)],
            vec![s("gm_Langpack_r_de"), s("gm_Langpack_Languageroot"), s("German"), Value::Int(4), Value::Int(200)],
            vec![s("gm_Langpack_r_en_US"), s("gm_Langpack_Languageroot"), s("English"), Value::Int(2), Value::Int(1)],
            vec![s("gm_Langpack_Languageroot"), s("gm_Root"), s("Languages"), Value::Int(3), Value::Int(1)],
        ];
        let component = vec![string_column("Component", true, false), string_column("Directory_", false, false)];
        let feature_components = vec![string_column("Feature_", true, false), string_column("Component_", true, false)];
        let tables = [
            ("Feature", feature, rows),
            ("Component", component, vec![vec![s("c_de"), s("INSTALLLOCATION")], vec![s("c_en"), s("INSTALLLOCATION")]]),
            ("FeatureComponents", feature_components, vec![vec![s("gm_Langpack_r_de"), s("c_de")], vec![s("gm_Langpack_r_en_US"), s("c_en")]]),
        ];
        Database::open(build(&tables, &[], None)).unwrap()
    }

    fn text(rows: &Rows) -> Vec<String> {
        rows.rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|f| match f {
                        Field::Null => "-".to_string(),
                        Field::Int(n) => n.to_string(),
                        Field::Str(s) => s.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    /// The queries LibreOffice's DLL custom actions make, and the forms
    /// Windows Installer's SQL has: backquoted and qualified names, string
    /// and integer literals, `?` parameters, AND/OR/NOT and parentheses,
    /// IS NULL, ORDER BY, DISTINCT and joins.
    #[test]
    fn selects_read_the_packages_tables() {
        let db = database();
        let run = |sql: &str, params: &[Field]| text(&run(&db, sql, params).unwrap());
        assert_eq!(
            run("SELECT `Feature` FROM `Feature` WHERE `Feature_Parent` = 'gm_Langpack_Languageroot'", &[]),
            ["gm_Langpack_r_de", "gm_Langpack_r_en_US"]
        );
        assert_eq!(run("SELECT * FROM Feature WHERE Feature = ?", &[Field::Str("gm_Root".into())]), ["gm_Root - LibreOffice 1 1"]);
        assert_eq!(run("select Feature, Level from Feature where Level > 1 or Display = 3", &[]), ["gm_Langpack_r_de 200", "gm_Langpack_Languageroot 1"]);
        assert_eq!(run("SELECT Feature FROM Feature WHERE Feature_Parent IS NULL", &[]), ["gm_Root"]);
        assert_eq!(run("SELECT Feature FROM Feature WHERE NOT (Level = 1) AND Feature_Parent IS NOT NULL", &[]), ["gm_Langpack_r_de"]);
        assert_eq!(run("SELECT Feature FROM Feature WHERE Feature_Parent <> 'gm_Root'", &[]), ["gm_Root", "gm_Langpack_r_de", "gm_Langpack_r_en_US"], "NULL differs");
        assert_eq!(run("SELECT Title FROM Feature WHERE Level >= ? AND Display < ?", &[Field::Int(1), Field::Int(3)]), ["LibreOffice", "English"]);
        assert_eq!(run("SELECT Feature FROM Feature ORDER BY Display", &[]), ["gm_Root", "gm_Langpack_r_en_US", "gm_Langpack_Languageroot", "gm_Langpack_r_de"]);
        assert_eq!(run("SELECT DISTINCT Directory_ FROM Component", &[]), ["INSTALLLOCATION"]);
        assert_eq!(
            run("SELECT `Feature`.`Title`, `Component`.`Component` FROM `Feature`, `FeatureComponents`, `Component` WHERE `Feature`.`Feature` = `FeatureComponents`.`Feature_` AND `FeatureComponents`.`Component_` = `Component`.`Component`", &[]),
            ["German c_de", "English c_en"]
        );
        assert_eq!(run("SELECT Feature FROM Feature WHERE Feature = 'nothing'", &[]), Vec::<String>::new());
        let rows = super::run(&db, "SELECT Feature, Feature_Parent, Level FROM Feature", &[]).unwrap();
        let kinds: Vec<(&str, &str)> = rows.columns.iter().map(|c| (c.name.as_str(), c.kind.as_str())).collect();
        assert_eq!(kinds[0].0, "Feature");
        assert_eq!(kinds[2], ("Level", "i2"));
        assert!(kinds[0].1.starts_with('s') && kinds[1].1.starts_with('S'), "{kinds:?}");
    }

    #[test]
    fn what_it_cannot_read_is_bad_query_syntax() {
        let db = database();
        for sql in [
            "SELECT FROM Feature",
            "SELECT Feature FROM Missing",
            "SELECT Nothing FROM Feature",
            "SELECT Feature FROM Feature WHERE",
            "SELECT Feature FROM Feature WHERE Feature = 'x",
            "DELETE FROM Feature",
            "SELECT Feature FROM Feature WHERE Nothing = 1",
        ] {
            assert_eq!(check(&db, sql).err(), Some(ERROR_BAD_QUERY_SYNTAX), "{sql}");
        }
        assert_eq!(parse("SELECT * FROM `Feature` WHERE `Level` = ? AND `Title` = ?").unwrap().parameters, 2);
    }
}
