//! The JSON-RPC 2.0 envelope as structs: a request, a notification and a response, whose `params`, `result` and error `data` are
//! whatever struct the method takes and answers, so no code writes `"jsonrpc": "2.0"` or reads `message["method"]` by hand.
//!
//! A body whose shape only the other end knows is a [`Carried`] (a Guatiao value that serde writes and reads), never a bare
//! `serde_json::Value`: read it into the method's own struct with [`Carried::read`], which names the member that does not fit.

use alloc::string::String;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use guatiao_serde::SerdeValue as Carried;

/// The `"jsonrpc": "2.0"` member: written as that text and refused when read as anything else.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Version;

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str("2.0")
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        if text == "2.0" {
            Ok(Self)
        } else {
            Err(D::Error::custom(alloc::format!(
                "jsonrpc is {text:?} where \"2.0\" was needed"
            )))
        }
    }
}

/// What a request is told apart from the others by: a number or a text.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(untagged)]
pub enum RpcId {
    /// A number.
    Number(i64),
    /// A text.
    Text(String),
}

impl From<i64> for RpcId {
    fn from(id: i64) -> Self {
        Self::Number(id)
    }
}

impl From<&str> for RpcId {
    fn from(id: &str) -> Self {
        Self::Text(id.into())
    }
}

impl From<String> for RpcId {
    fn from(id: String) -> Self {
        Self::Text(id)
    }
}

const fn nothing<T>() -> Option<T> {
    None
}

/// A call that expects an answer.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Request<P = Carried> {
    /// Always `2.0`.
    pub jsonrpc: Version,
    /// What the answer will carry back.
    pub id: RpcId,
    /// The method called.
    pub method: String,
    /// Its parameters, when it takes any.
    #[serde(default = "nothing", skip_serializing_if = "Option::is_none")]
    pub params: Option<P>,
}

impl<P> Request<P> {
    /// A call of `method` that `id` will be answered under, with `params`.
    #[must_use]
    pub fn new(id: impl Into<RpcId>, method: impl Into<String>, params: P) -> Self {
        Self {
            jsonrpc: Version,
            id: id.into(),
            method: method.into(),
            params: Some(params),
        }
    }

    /// A call of `method` that takes no parameters.
    #[must_use]
    pub fn bare(id: impl Into<RpcId>, method: impl Into<String>) -> Self {
        Self {
            jsonrpc: Version,
            id: id.into(),
            method: method.into(),
            params: None,
        }
    }
}

/// A message that expects no answer.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Notification<P = Carried> {
    /// Always `2.0`.
    pub jsonrpc: Version,
    /// The method named.
    pub method: String,
    /// Its parameters, when it takes any.
    #[serde(default = "nothing", skip_serializing_if = "Option::is_none")]
    pub params: Option<P>,
}

impl<P> Notification<P> {
    /// A notice of `method` with `params`.
    #[must_use]
    pub fn new(method: impl Into<String>, params: P) -> Self {
        Self {
            jsonrpc: Version,
            method: method.into(),
            params: Some(params),
        }
    }

    /// A notice of `method` that takes no parameters.
    #[must_use]
    pub fn bare(method: impl Into<String>) -> Self {
        Self {
            jsonrpc: Version,
            method: method.into(),
            params: None,
        }
    }
}

/// Why a call failed.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct RpcError<D = Carried> {
    /// What kind of failure: one of the codes of [`code`], or the server's own.
    pub code: i64,
    /// In a few words.
    pub message: String,
    /// More about it, when there is.
    #[serde(default = "nothing", skip_serializing_if = "Option::is_none")]
    pub data: Option<D>,
}

impl<D> RpcError<D> {
    /// A failure `code` said as `message`.
    #[must_use]
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// The same, with `data` saying more.
    #[must_use]
    pub fn with_data(mut self, data: D) -> Self {
        self.data = Some(data);
        self
    }
}

impl<D> core::fmt::Display for RpcError<D> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

/// The codes the specification reserves.
pub mod code {
    /// The text is not JSON.
    pub const PARSE: i64 = -32700;
    /// The JSON is not a request.
    pub const INVALID_REQUEST: i64 = -32600;
    /// The method is not there.
    pub const NO_METHOD: i64 = -32601;
    /// The parameters are not what the method takes.
    pub const INVALID_PARAMS: i64 = -32602;
    /// The method failed.
    pub const INTERNAL: i64 = -32603;
}

/// What an answer holds: the result, or the error.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome<R = Carried, D = Carried> {
    /// What the method answered.
    Result(R),
    /// Why it did not.
    Error(RpcError<D>),
}

/// The answer to a [`Request`]: a result, or an error.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Response<R = Carried, D = Carried> {
    /// Always `2.0`.
    pub jsonrpc: Version,
    /// The id of the request answered; none for a message that could not be read far enough to have one (written as `null`).
    pub id: Option<RpcId>,
    /// The result or the error.
    #[serde(flatten)]
    pub outcome: Outcome<R, D>,
}

impl<R, D> Response<R, D> {
    /// The answer `result` to the request `id`.
    #[must_use]
    pub fn ok(id: impl Into<RpcId>, result: R) -> Self {
        Self {
            jsonrpc: Version,
            id: Some(id.into()),
            outcome: Outcome::Result(result),
        }
    }

    /// The failure `error` of the request `id`.
    #[must_use]
    pub fn failed(id: impl Into<RpcId>, error: RpcError<D>) -> Self {
        Self {
            jsonrpc: Version,
            id: Some(id.into()),
            outcome: Outcome::Error(error),
        }
    }

    /// The failure `error` of a message that had no readable id.
    #[must_use]
    pub fn unaddressed(error: RpcError<D>) -> Self {
        Self {
            jsonrpc: Version,
            id: None,
            outcome: Outcome::Error(error),
        }
    }

    /// The result, or the error the answer carries.
    ///
    /// # Errors
    ///
    /// The answer's error.
    pub fn into_result(self) -> Result<R, RpcError<D>> {
        match self.outcome {
            Outcome::Result(result) => Ok(result),
            Outcome::Error(error) => Err(error),
        }
    }
}

/// One message of a JSON-RPC stream, told apart by its members: a request has an `id` and a `method`, a notification a `method`
/// only, a response an `id` and a `result` or an `error`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum Message<P = Carried, R = Carried, D = Carried> {
    /// A call that expects an answer.
    Request(Request<P>),
    /// A message that expects none.
    Notification(Notification<P>),
    /// The answer to a call.
    Response(Response<R, D>),
}

#[cfg(test)]
mod tests {
    use guatiao::{FromValue, Schema, ToValue};
    use serde_json::json;

    use super::*;

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Add {
        a: u32,
        b: u32,
    }

    #[derive(ToValue, FromValue, Schema, Debug, PartialEq)]
    #[map(crate = ::guatiao)]
    struct Pair {
        a: u32,
        b: u32,
    }

    #[test]
    fn a_request_is_the_envelope_the_specification_writes() {
        let call = Request::new(7, "add", Add { a: 1, b: 2 });
        assert_eq!(
            serde_json::to_value(&call).unwrap(),
            json!({"jsonrpc": "2.0", "id": 7, "method": "add", "params": {"a": 1, "b": 2}})
        );
        let back: Request<Add> =
            serde_json::from_str(&serde_json::to_string(&call).unwrap()).unwrap();
        assert_eq!(back, call);
    }

    #[test]
    fn a_notification_has_no_id_and_a_text_id_is_kept() {
        let text = serde_json::to_string(&Notification::<Add>::bare("tick")).unwrap();
        assert!(!text.contains("\"id\""), "{text}");
        let call: Request =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":"abc","method":"m"}"#).unwrap();
        assert_eq!(call.id, RpcId::from("abc"));
        assert!(call.params.is_none());
    }

    #[test]
    fn open_params_are_read_into_the_methods_struct_naming_the_member() {
        let call: Request = serde_json::from_str(
            r#"{"jsonrpc":"2.0","id":1,"method":"m","params":{"a":1,"b":"x"}}"#,
        )
        .unwrap();
        let why = call.params.unwrap().read::<Pair>().unwrap_err().to_string();
        assert!(why.contains('b'), "{why}");
    }

    #[test]
    fn another_version_is_refused() {
        let why = serde_json::from_str::<Request>(r#"{"jsonrpc":"1.0","id":1,"method":"m"}"#)
            .unwrap_err()
            .to_string();
        assert!(why.contains("jsonrpc"), "{why}");
    }

    #[test]
    fn a_response_is_a_result_or_an_error() {
        let ok: Response<u32> = Response::ok(1, 3);
        assert_eq!(
            serde_json::to_value(&ok).unwrap(),
            json!({"jsonrpc": "2.0", "id": 1, "result": 3})
        );
        assert_eq!(ok.into_result().unwrap(), 3);
        let failed: Response<u32> = serde_json::from_str(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"no"}}"#,
        )
        .unwrap();
        assert_eq!(failed.into_result().unwrap_err().code, code::NO_METHOD);
    }

    #[test]
    fn an_error_with_data_and_an_unaddressed_one_are_written_whole() {
        let failed: Response<u32, Add> = Response::failed(
            "x",
            RpcError::new(-32000, "no").with_data(Add { a: 1, b: 2 }),
        );
        assert_eq!(
            serde_json::to_value(&failed).unwrap(),
            json!({"jsonrpc": "2.0", "id": "x", "error": {"code": -32000, "message": "no", "data": {"a": 1, "b": 2}}})
        );
        let lost: Response<u32> = Response::unaddressed(RpcError::new(code::PARSE, "parse error"));
        assert_eq!(
            serde_json::to_value(&lost).unwrap(),
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}})
        );
        let back: Response<u32> =
            serde_json::from_value(serde_json::to_value(&lost).unwrap()).unwrap();
        assert_eq!(back, lost);
    }

    #[test]
    fn a_null_result_is_a_result() {
        let answer: Response =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":1,"result":null}"#).unwrap();
        assert!(answer.into_result().is_ok());
    }

    #[test]
    fn a_message_is_told_by_its_members() {
        let line = |text: &str| serde_json::from_str::<Message>(text).unwrap();
        assert!(matches!(
            line(r#"{"jsonrpc":"2.0","id":1,"method":"m"}"#),
            Message::Request(_)
        ));
        assert!(matches!(
            line(r#"{"jsonrpc":"2.0","method":"m","params":{}}"#),
            Message::Notification(_)
        ));
        assert!(matches!(
            line(r#"{"jsonrpc":"2.0","id":1,"result":{"x":1}}"#),
            Message::Response(_)
        ));
        assert!(matches!(
            line(r#"{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"m"}}"#),
            Message::Response(_)
        ));
        assert!(serde_json::from_str::<Message>(r#"{"jsonrpc":"2.0"}"#).is_err());
    }
}
