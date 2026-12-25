//! 内部辅助：把枚举按 JSON 字符串叶子编码/解码。

use core::marker::PhantomData;

use abs_denco::message::{
    DecodeAction, EncodeAck, EncodeAction, TagWidth, TokenEvent, TokenKind, TrMessageDecoder,
    TrMessageEncoder, TrMessageError, ValueRef,
};

/// 可映射为稳定字符串名的枚举。
///
/// @ability model
/// @domain core_model_protocol
/// @layer core_layer
pub(crate) trait TrWireName: Sized {
    /// 返回枚举值的线上字符串名。
    fn wire_name_(&self) -> &'static str;

    /// 由线上字符串名解析枚举值。
    fn from_wire_name_(name: &str) -> Option<Self>;
}

/// 字符串叶子编码器。
///
/// @ability model
/// @domain core_model_protocol
/// @layer core_layer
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
///
/// @ability model
/// @domain core_model_protocol
/// @layer core_layer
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

/// 为只有 unit 变体的枚举生成按稳定字符串名编码/解码所需的实现。
///
/// 宏同时提供 `name`、`parse_name` 与 `denco_encoder` / `denco_decoder` 入口，
/// 供 `denco_macro` 派生类型与外部调用方使用。
macro_rules! impl_wire_string_enum_ {
    ($ty:ident, { $($variant:ident => $name:literal),* $(,)? }) => {
        impl crate::wire_enum::TrWireName for $ty {
            fn wire_name_(&self) -> &'static str {
                self.name()
            }

            fn from_wire_name_(name: &str) -> Option<Self> {
                Self::parse_name(name)
            }
        }

        impl abs_denco::message::TrEncode for $ty {
            fn encoder_with_ctx<'v, C>(
                &'v self,
                _ctx: C,
            ) -> impl abs_denco::message::TrMessageEncoder<'v, Value = Self>
            where
                C: abs_denco::message::TrEncodeCtx,
                Self: 'v,
            {
                crate::wire_enum::WireStringEncoder_::<Self>::new_(self.name())
            }
        }

        impl abs_denco::message::TrDecode for $ty {
            type Alloc = alloc::alloc::Global;

            fn decoder_with_ctx<C>(
                _ctx: C,
            ) -> impl abs_denco::message::TrMessageDecoder<Output = Self>
            where
                C: abs_denco::message::TrDecodeCtx<Alloc = Self::Alloc>,
            {
                crate::wire_enum::WireStringDecoder_::<Self>::new_()
            }
        }

        impl $ty {
            /// 返回枚举值的线上字符串名。
            pub const fn name(&self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }

            /// 由线上字符串名解析枚举值。
            pub fn parse_name(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)*
                    _ => None,
                }
            }

            /// 构造 denco 编码入口，供协议派生类型与调用方使用。
            pub fn denco_encoder<'v>(
                &'v self,
                _config: &abs_denco::message::MessageConfig,
            ) -> impl abs_denco::message::TrMessageEncoder<'v, Value = Self> + use<'v> {
                crate::wire_enum::WireStringEncoder_::<Self>::new_(self.name())
            }

            /// 构造 denco 解码入口，供协议派生类型与调用方使用。
            pub fn denco_decoder(
                _config: &abs_denco::message::MessageConfig,
            ) -> impl abs_denco::message::TrMessageDecoder<Output = Self> + use<> {
                crate::wire_enum::WireStringDecoder_::<Self>::new_()
            }
        }
    };
}

pub(crate) use impl_wire_string_enum_;
