use jiff::Zoned;

use crate::RADYKO_TZ_NAME;

pub fn now_in_tz_tokyo() -> Zoned {
    Zoned::now()
        .datetime()
        .in_tz(RADYKO_TZ_NAME)
        .expect("RADYKO_TZ_NAME is a valid compile-time constant")
}
