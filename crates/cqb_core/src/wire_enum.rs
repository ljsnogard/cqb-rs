//! 内部辅助：把枚举按 JSON 字符串叶子编码/解码。

use core::marker::PhantomData;

use abs_denco::message::{
    DecodeAction, EncodeAck, EncodeAction, TagWidth, TokenEvent, TokenKind, TrMessageDecoder,
    TrMessageEncoder, TrMessageError, ValueRef,
};

/// 可映射为稳定字符串名的枚举。
pub(crate) trait TrWireName: Sized {
    /// 返回枚举值的线上字符串名。
    fn wire_name_(&self) -> &'static str;

    /// 由线上字符串名解析枚举值。
    fn from_wire_name_(name: &str) -> Option<Self>;
}

/// 字符串叶子编码器。
pub(crate) struct WireStringEncoder_<T: TrWireName> {
    /// 待写出的字符串。
    value_: &'static str,
    /// 是否已写出。
    done_: bool,
    /// 逻辑值类型标记。
    marker_: PhantomData<fn() -> T>,
}

impl<T: TrWireName> WireStringEncoder_<T> {
    /// 构造编码器。
    pub(crate) fn new_(value: &'static str) -> Self {
        Self {
            value_: value,
            done_: false,
            marker_: PhantomData,
        }
    }
}

impl<'v, T: TrWireName> TrMessageEncoder<'v> for WireStringEncoder_<T> {
    type Value = T;

    const TAG_WIDTH: TagWidth = TagWidth::U16;

    fn next(&mut self) -> EncodeAction<'v> {
        if self.done_ {
            EncodeAction::Done
        } else {
            EncodeAction::WriteValue {
                kind: TokenKind::String,
                value: ValueRef::String(self.value_),
            }
        }
    }

    fn ack(&mut self, ack: EncodeAck) {
        if ack == EncodeAck::Value {
            self.done_ = true;
        }
    }
}

/// 字符串叶子解码器。
pub(crate) struct WireStringDecoder_<T: TrWireName> {
    /// 已解析出的值。
    got_: Option<T>,
}

impl<T: TrWireName> WireStringDecoder_<T> {
    /// 构造解码器。
    pub(crate) fn new_() -> Self {
        Self { got_: None }
    }
}

impl<T: TrWireName> TrMessageDecoder for WireStringDecoder_<T> {
    type Output = T;

    const TAG_WIDTH: TagWidth = TagWidth::U16;

    fn start(&self) -> DecodeAction {
        DecodeAction::NeedValue {
            kind: TokenKind::String,
        }
    }

    fn on_event(&mut self, event: TokenEvent<'_>) -> Result<DecodeAction, TrMessageError> {
        match event {
            TokenEvent::Value {
                kind: TokenKind::String,
                value: ValueRef::String(text),
            } => {
                let Some(value) = T::from_wire_name_(text) else {
                    return Err(TrMessageError::UnknownVariant);
                };
                self.got_ = Some(value);
                Ok(DecodeAction::Done)
            }
            _ => Err(TrMessageError::WrongType),
        }
    }

    fn finish(self) -> Result<Self::Output, Self> {
        match self.got_ {
            Some(value) => Ok(value),
            None => Err(self),
        }
    }
}
