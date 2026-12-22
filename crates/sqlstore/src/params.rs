//! Dynamic SQL values and parameter binding types.

#[derive(Clone, Debug)]
pub enum Value {
    Null,
    NullInt,
    NullText,
    NullReal,
    NullBlob,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

pub trait ToSql {
    fn to_sql(&self) -> Value;

    fn null_sql() -> Value {
        Value::Null
    }
}

impl<T: ToSql + ?Sized> ToSql for &T {
    fn to_sql(&self) -> Value {
        (*self).to_sql()
    }
}

impl<T: ToSql + ?Sized> ToSql for Box<T> {
    fn to_sql(&self) -> Value {
        (**self).to_sql()
    }
}

impl ToSql for Value {
    fn to_sql(&self) -> Value {
        self.clone()
    }
}

impl ToSql for std::borrow::Cow<'_, str> {
    fn to_sql(&self) -> Value {
        Value::Text(self.as_ref().to_string())
    }

    fn null_sql() -> Value {
        Value::NullText
    }
}

impl ToSql for std::borrow::Cow<'_, [u8]> {
    fn to_sql(&self) -> Value {
        Value::Blob(self.as_ref().to_vec())
    }

    fn null_sql() -> Value {
        Value::NullBlob
    }
}

impl ToSql for str {
    fn to_sql(&self) -> Value {
        Value::Text(self.to_string())
    }

    fn null_sql() -> Value {
        Value::NullText
    }
}

impl ToSql for String {
    fn to_sql(&self) -> Value {
        Value::Text(self.clone())
    }

    fn null_sql() -> Value {
        Value::NullText
    }
}

impl ToSql for i64 {
    fn to_sql(&self) -> Value {
        Value::Integer(*self)
    }

    fn null_sql() -> Value {
        Value::NullInt
    }
}

impl ToSql for i32 {
    fn to_sql(&self) -> Value {
        Value::Integer(i64::from(*self))
    }

    fn null_sql() -> Value {
        Value::NullInt
    }
}

impl ToSql for usize {
    fn to_sql(&self) -> Value {
        Value::Integer(i64::try_from(*self).unwrap_or(i64::MAX))
    }

    fn null_sql() -> Value {
        Value::NullInt
    }
}

impl ToSql for u64 {
    fn to_sql(&self) -> Value {
        Value::Integer(i64::try_from(*self).unwrap_or(i64::MAX))
    }

    fn null_sql() -> Value {
        Value::NullInt
    }
}

impl ToSql for u32 {
    fn to_sql(&self) -> Value {
        Value::Integer(i64::from(*self))
    }

    fn null_sql() -> Value {
        Value::NullInt
    }
}

impl ToSql for i16 {
    fn to_sql(&self) -> Value {
        Value::Integer(i64::from(*self))
    }

    fn null_sql() -> Value {
        Value::NullInt
    }
}

impl ToSql for bool {
    fn to_sql(&self) -> Value {
        Value::Integer(i64::from(*self))
    }

    fn null_sql() -> Value {
        Value::NullInt
    }
}

impl ToSql for f64 {
    fn to_sql(&self) -> Value {
        Value::Real(*self)
    }

    fn null_sql() -> Value {
        Value::NullReal
    }
}

impl ToSql for Vec<u8> {
    fn to_sql(&self) -> Value {
        Value::Blob(self.clone())
    }

    fn null_sql() -> Value {
        Value::NullBlob
    }
}

impl ToSql for [u8] {
    fn to_sql(&self) -> Value {
        Value::Blob(self.to_vec())
    }
}

impl<T: ToSql> ToSql for Option<T> {
    fn to_sql(&self) -> Value {
        match self {
            Some(v) => v.to_sql(),
            None => T::null_sql(),
        }
    }
}

pub struct Params(pub Vec<Value>);

pub trait IntoParams {
    fn into_params(self) -> Vec<Value>;
}

impl IntoParams for Params {
    fn into_params(self) -> Vec<Value> {
        self.0
    }
}

impl IntoParams for () {
    fn into_params(self) -> Vec<Value> {
        Vec::new()
    }
}

impl IntoParams for [Value; 0] {
    fn into_params(self) -> Vec<Value> {
        Vec::new()
    }
}

impl IntoParams for Vec<Value> {
    fn into_params(self) -> Vec<Value> {
        self
    }
}

macro_rules! array_params {
    ($($n:expr),+ $(,)?) => {
        $(impl<T: ToSql> IntoParams for [T; $n] {
            fn into_params(self) -> Vec<Value> {
                self.iter().map(ToSql::to_sql).collect()
            }
        })+
    };
}
array_params!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16);

impl<T: ToSql> IntoParams for &[T] {
    fn into_params(self) -> Vec<Value> {
        self.iter().map(ToSql::to_sql).collect()
    }
}

pub struct ParamsFromIter<I>(I);

impl<I, T> IntoParams for ParamsFromIter<I>
where
    I: IntoIterator<Item = T>,
    T: ToSql,
{
    fn into_params(self) -> Vec<Value> {
        self.0.into_iter().map(|v| v.to_sql()).collect()
    }
}

pub fn params_from_iter<I, T>(iter: I) -> ParamsFromIter<I::IntoIter>
where
    I: IntoIterator<Item = T>,
    T: ToSql,
{
    ParamsFromIter(iter.into_iter())
}

#[macro_export]
macro_rules! params {
    ($($value:expr),* $(,)?) => {
        $crate::Params(vec![$($crate::ToSql::to_sql(&$value)),*])
    };
}
