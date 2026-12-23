/// Compiles a function twice: for every processor, and for PCs with AVX2, which do eight pixels
/// at a time. Both give exactly the same numbers, because every step in such a function is
/// rounded in the same way everywhere. So a drawing comes out the same on every computer.
///
/// Macs with Apple chips need nothing special: their usual code already does four at a time.
#[macro_export]
macro_rules! fast {
    ($(#[$note:meta])* $see:vis fn $name:ident($($arg:ident: $kind:ty),* $(,)?) $body:block) => {
        $(#[$note])*
        $see fn $name($($arg: $kind),*) {
            #[inline(always)]
            fn plain($($arg: $kind),*) $body

            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn with_avx2($($arg: $kind),*) {
                    plain($($arg),*)
                }
                if ::std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: this processor has AVX2, that was just checked.
                    return unsafe { with_avx2($($arg),*) };
                }
            }
            plain($($arg),*)
        }
    };
}
