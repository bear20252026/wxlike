//! Dynamic SQL result row decoding.

use sqlx::{Column as _, Row as _, TypeInfo as _, ValueRef as _};

use crate::{Error, Value};

pub struct Row {
    pub(crate) values: Vec<Option<Value>>,
    pub(crate) columns: Vec<String>,
}

impl Row {
    pub(crate) fn from_pg(row: &sqlx::postgres::PgRow) -> Result<Self, Error> {
        let columns = row.columns().iter().map(|c| c.name().to_string()).collect();
        let mut values = Vec::with_capacity(row.len());
        for i in 0..row.len() {
            let raw = row.try_get_raw(i).map_err(|e| Error::Pg(e.to_string()))?;
            if raw.is_null() {
                values.push(None);
                continue;
            }
            let kind = row.columns()[i].type_info().name();
            let val = match kind {
                "BOOL" => Value::Integer(i64::from(
                    row.try_get::<bool, _>(i)
                        .map_err(|e| Error::Pg(e.to_string()))?,
                )),
                "INT2" => Value::Integer(i64::from(
                    row.try_get::<i16, _>(i)
                        .map_err(|e| Error::Pg(e.to_string()))?,
                )),
                "INT4" => Value::Integer(i64::from(
                    row.try_get::<i32, _>(i)
                        .map_err(|e| Error::Pg(e.to_string()))?,
                )),
                "INT8" => Value::Integer(
                    row.try_get::<i64, _>(i)
                        .map_err(|e| Error::Pg(e.to_string()))?,
                ),
                "FLOAT4" => Value::Real(f64::from(
                    row.try_get::<f32, _>(i)
                        .map_err(|e| Error::Pg(e.to_string()))?,
                )),
                "FLOAT8" => Value::Real(
                    row.try_get::<f64, _>(i)
                        .map_err(|e| Error::Pg(e.to_string()))?,
                ),
                "NUMERIC" => Value::Text(decode_numeric(
                    raw.as_bytes().map_err(|e| Error::Pg(e.to_string()))?,
                )?),
                "BYTEA" => Value::Blob(
                    row.try_get::<Vec<u8>, _>(i)
                        .map_err(|e| Error::Pg(e.to_string()))?,
                ),
                _ => Value::Text(
                    row.try_get::<String, _>(i)
                        .map_err(|e| Error::Pg(e.to_string()))?,
                ),
            };
            values.push(Some(val));
        }
        Ok(Self { values, columns })
    }

    pub fn get<I: ColumnIndex, T: FromValue>(&self, idx: I) -> Result<T, Error> {
        let idx = idx.index(&self.columns)?;
        let value = self
            .values
            .get(idx)
            .ok_or_else(|| Error::Conversion(format!("column index {idx} out of range")))?;
        T::from_value(value.as_ref())
    }
}

pub trait ColumnIndex {
    fn index(self, columns: &[String]) -> Result<usize, Error>;
}

impl ColumnIndex for usize {
    fn index(self, _columns: &[String]) -> Result<usize, Error> {
        Ok(self)
    }
}

impl ColumnIndex for i32 {
    fn index(self, _columns: &[String]) -> Result<usize, Error> {
        Ok(self.max(0) as usize)
    }
}

impl ColumnIndex for &str {
    fn index(self, columns: &[String]) -> Result<usize, Error> {
        columns
            .iter()
            .position(|c| c == self)
            .ok_or_else(|| Error::Conversion(format!("unknown column: {self}")))
    }
}

impl ColumnIndex for String {
    fn index(self, columns: &[String]) -> Result<usize, Error> {
        self.as_str().index(columns)
    }
}

pub trait FromValue: Sized {
    fn from_value(value: Option<&Value>) -> Result<Self, Error>;
}

impl FromValue for String {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        match value {
            Some(Value::Text(s)) => Ok(s.clone()),
            Some(Value::Integer(i)) => Ok(i.to_string()),
            _ => Err(Error::Conversion("expected text".into())),
        }
    }
}

impl FromValue for i64 {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        match value {
            Some(Value::Integer(i)) => Ok(*i),
            Some(Value::Text(s)) => s
                .parse()
                .map_err(|_| Error::Conversion("expected integer".into())),
            _ => Err(Error::Conversion("expected integer".into())),
        }
    }
}

impl FromValue for i32 {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        i64::from_value(value).map(|v| v as i32)
    }
}

impl FromValue for u64 {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        i64::from_value(value).map(|v| v.max(0) as u64)
    }
}

impl FromValue for u32 {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        u64::from_value(value).map(|v| v as u32)
    }
}

impl FromValue for bool {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        match value {
            Some(Value::Integer(i)) => Ok(*i != 0),
            Some(Value::Text(s)) => Ok(s == "1" || s.eq_ignore_ascii_case("true")),
            _ => Err(Error::Conversion("expected bool".into())),
        }
    }
}

impl FromValue for f64 {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        match value {
            Some(Value::Real(f)) => Ok(*f),
            Some(Value::Integer(i)) => Ok(*i as f64),
            Some(Value::Text(s)) => s
                .parse()
                .map_err(|_| Error::Conversion("expected real".into())),
            _ => Err(Error::Conversion("expected real".into())),
        }
    }
}

impl FromValue for Vec<u8> {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        match value {
            Some(Value::Blob(b)) => Ok(b.clone()),
            Some(Value::Text(s)) => Ok(s.as_bytes().to_vec()),
            _ => Err(Error::Conversion("expected blob".into())),
        }
    }
}

impl<T: FromValue> FromValue for Option<T> {
    fn from_value(value: Option<&Value>) -> Result<Self, Error> {
        match value {
            None => Ok(None),
            Some(
                Value::Null | Value::NullInt | Value::NullText | Value::NullReal | Value::NullBlob,
            ) => Ok(None),
            Some(v) => T::from_value(Some(v)).map(Some),
        }
    }
}

pub trait OptionalExtension<T> {
    fn optional(self) -> Result<Option<T>, Error>;
}

impl<T> OptionalExtension<T> for Result<T, Error> {
    fn optional(self) -> Result<Option<T>, Error> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Decode PostgreSQL binary `numeric` into its canonical decimal text.
///
/// `SUM(...)` over integer columns yields `numeric` on PostgreSQL, while SQLite
/// returns an integer. Keeping the exact decimal text lets callers read it as
/// either `i64` or `f64` via the same `FromValue` path without adding a decimal
/// arithmetic dependency.
fn decode_numeric(bytes: &[u8]) -> Result<String, Error> {
    let bad = || Error::Conversion("invalid pg numeric".into());
    if bytes.len() < 8 || !(bytes.len() - 8).is_multiple_of(2) {
        return Err(bad());
    }
    let ndigits = i16::from_be_bytes([bytes[0], bytes[1]]);
    let weight = i16::from_be_bytes([bytes[2], bytes[3]]);
    let sign = u16::from_be_bytes([bytes[4], bytes[5]]);
    let dscale = i16::from_be_bytes([bytes[6], bytes[7]]);
    if ndigits < 0 || dscale < 0 {
        return Err(bad());
    }
    let n = ndigits as usize;
    if bytes.len() != 8 + n * 2 {
        return Err(bad());
    }
    if sign == 0xC000 {
        return Ok("NaN".into());
    }
    let mut digits = Vec::with_capacity(n);
    for i in 0..n {
        let off = 8 + i * 2;
        digits.push(u16::from_be_bytes([bytes[off], bytes[off + 1]]));
    }
    let mut out = String::new();
    if sign == 0x4000 {
        out.push('-');
    }
    if weight < 0 {
        out.push('0');
    } else {
        for i in 0..=weight as usize {
            let d = digits.get(i).copied().unwrap_or(0);
            if i == 0 {
                out.push_str(&d.to_string());
            } else {
                out.push_str(&format!("{d:04}"));
            }
        }
    }
    if dscale > 0 {
        out.push('.');
        let mut frac = String::new();
        let mut idx = weight.saturating_add(1).max(0) as usize;
        while frac.len() < dscale as usize {
            let d = digits.get(idx).copied().unwrap_or(0);
            frac.push_str(&format!("{d:04}"));
            idx += 1;
        }
        frac.truncate(dscale as usize);
        out.push_str(&frac);
    }
    Ok(out)
}

#[cfg(test)]
mod numeric_tests {
    use super::decode_numeric;

    fn numeric(weight: i16, sign: u16, dscale: i16, digits: &[u16]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(digits.len() as i16).to_be_bytes());
        out.extend_from_slice(&weight.to_be_bytes());
        out.extend_from_slice(&sign.to_be_bytes());
        out.extend_from_slice(&dscale.to_be_bytes());
        for d in digits {
            out.extend_from_slice(&d.to_be_bytes());
        }
        out
    }

    #[test]
    fn decode_numeric_formats_integer_and_fraction() {
        assert_eq!(decode_numeric(&numeric(0, 0, 0, &[])).unwrap(), "0");
        assert_eq!(
            decode_numeric(&numeric(0, 0, 2, &[123, 4500])).unwrap(),
            "123.45"
        );
        assert_eq!(
            decode_numeric(&numeric(-1, 0x4000, 1, &[5000])).unwrap(),
            "-0.5"
        );
        assert_eq!(
            decode_numeric(&numeric(1, 0, 0, &[1, 234])).unwrap(),
            "10234"
        );
    }
}
