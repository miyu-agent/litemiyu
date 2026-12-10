//! `json!`：照 `serde_json::json!` 的写法造一棵 [`Value`](super::Value)。对象的键是字面或者括号里的表达式；值是 `null`、
//! 一列、一个对象，或者任何能 [`ToJson`](super::ToJson) 的表达式。

/// 照 JSON 的写法造一棵树（同 `serde_json::json!`）。
macro_rules! json {
    (null) => {
        $crate::json::Value::Null
    };
    ([]) => {
        $crate::json::Value::Array(::std::vec::Vec::new())
    };
    ([ $($tt:tt)+ ]) => {{
        // 一个个推进去是这个宏的写法（同 `serde_json::json!`），不是忘了用 `vec![…]`。
        #[allow(clippy::vec_init_then_push)]
        let items = {
            let mut items = ::std::vec::Vec::new();
            $crate::json::json_array!(items; $($tt)+);
            items
        };
        $crate::json::Value::Array(items)
    }};
    ({}) => {
        $crate::json::Value::Object($crate::json::Map::new())
    };
    ({ $($tt:tt)+ }) => {
        $crate::json::Value::Object({
            #[allow(unused_mut)]
            let mut map = $crate::json::Map::new();
            $crate::json::json_object!(map; $($tt)+);
            map
        })
    };
    ($other:expr) => {
        $crate::json::ToJson::to_json(&$other)
    };
}

/// 一列里的值，一个个推进 `$items`。
macro_rules! json_array {
    ($items:ident;) => {};
    ($items:ident; null $(, $($rest:tt)*)?) => {
        $items.push($crate::json::Value::Null);
        $crate::json::json_array!($items; $($($rest)*)?);
    };
    ($items:ident; [ $($inner:tt)* ] $(, $($rest:tt)*)?) => {
        $items.push($crate::json::json!([ $($inner)* ]));
        $crate::json::json_array!($items; $($($rest)*)?);
    };
    ($items:ident; { $($inner:tt)* } $(, $($rest:tt)*)?) => {
        $items.push($crate::json::json!({ $($inner)* }));
        $crate::json::json_array!($items; $($($rest)*)?);
    };
    ($items:ident; $value:expr $(, $($rest:tt)*)?) => {
        $items.push($crate::json::json!($value));
        $crate::json::json_array!($items; $($($rest)*)?);
    };
}

/// 对象里的格，一格格插进 `$map`。
macro_rules! json_object {
    ($map:ident;) => {};
    ($map:ident; $key:literal : $($rest:tt)*) => {
        $crate::json::json_value!($map; ($key); $($rest)*);
    };
    ($map:ident; ($key:expr) : $($rest:tt)*) => {
        $crate::json::json_value!($map; ($key); $($rest)*);
    };
}

/// 对象里一格的值（键已经读了），插好接着读下一格。
macro_rules! json_value {
    ($map:ident; ($key:expr); null $(, $($rest:tt)*)?) => {
        $map.insert(::std::string::String::from($key), $crate::json::Value::Null);
        $crate::json::json_object!($map; $($($rest)*)?);
    };
    ($map:ident; ($key:expr); [ $($inner:tt)* ] $(, $($rest:tt)*)?) => {
        $map.insert(::std::string::String::from($key), $crate::json::json!([ $($inner)* ]));
        $crate::json::json_object!($map; $($($rest)*)?);
    };
    ($map:ident; ($key:expr); { $($inner:tt)* } $(, $($rest:tt)*)?) => {
        $map.insert(::std::string::String::from($key), $crate::json::json!({ $($inner)* }));
        $crate::json::json_object!($map; $($($rest)*)?);
    };
    ($map:ident; ($key:expr); $value:expr $(, $($rest:tt)*)?) => {
        $map.insert(::std::string::String::from($key), $crate::json::json!($value));
        $crate::json::json_object!($map; $($($rest)*)?);
    };
}

pub(crate) use {json, json_array, json_object, json_value};
