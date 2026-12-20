//! Version 1 hook payloads use a one-byte version, then a little-endian
//! IEEE-754 f64 for the value being chained, followed by the context fields
//! in declaration order. Form IDs and source codes are little-endian u32
//! values, absent IDs are zero, and a boolean is a single byte (0 or 1).
//! The output is exactly nine bytes: the same version and a single f64.
//! Payload lengths below include the version. No padding or trailing bytes.

pub const HOOK_PAYLOAD_VERSION: u8 = 1;

macro_rules! payload {
    ($input:ident, $output:ident, $field:ident, $len:literal, { $($context:ident: $ty:ty),+ }) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $input {
            pub base: f64,
            $(pub $context: $ty,)+
        }

        impl $input {
            pub const ENCODED_BYTES: usize = $len;
        }

        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $output {
            pub $field: f64,
        }
    };
}

payload!(DamageInput, DamageOutput, damage, 21, { target: u32, attacker: Option<u32>, weapon: Option<u32> });
payload!(HitChanceInput, HitChanceOutput, percent, 17, { target: u32, weapon: u32 });
payload!(BarterPriceInput, BarterPriceOutput, caps, 18, { vendor: u32, item: u32, buying: bool });
payload!(XpRewardInput, XpRewardOutput, xp, 13, { source: u32 });
payload!(LootRollInput, LootRollOutput, rolls, 17, { holder: u32, list: u32 });
payload!(FallDamageInput, FallDamageOutput, damage, 13, { actor: u32 });
