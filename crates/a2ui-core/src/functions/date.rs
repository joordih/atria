use std::borrow::Cow;

use serde_json::{Map, Value};

use crate::error::A2uiError;
use crate::expressions::coerce_to_string;
use crate::functions::{EvalContext, FunctionRegistry, get_arg};

pub(super) fn fn_format_date(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let fmt = get_arg(args, "format", ctx, reg)?
        .map_or_else(|| "yyyy-MM-dd".to_string(), |v| coerce_to_string(&v));

    let raw = coerce_to_string(&val);
    if fmt == "ISO" {
        let Some(utc_dt) = parse_iso_utc_datetime(&raw) else {
            return Ok(Value::String(String::new()));
        };
        let millis = utc_dt.subsec_nanosecond() / 1_000_000;
        return Ok(Value::String(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{millis:03}Z",
            utc_dt.year(),
            utc_dt.month(),
            utc_dt.day(),
            utc_dt.hour(),
            utc_dt.minute(),
            utc_dt.second(),
        )));
    }
    let Some(dt) = parse_iso_datetime_preserving_written(&raw) else {
        return Ok(Value::String(String::new()));
    };
    Ok(Value::String(format_tr35_date(&dt, &fmt)))
}

fn parse_iso_utc_datetime(raw: &str) -> Option<jiff::civil::DateTime> {
    let s = raw.trim();
    if let Ok(ts) = s.parse::<jiff::Timestamp>() {
        return Some(ts.to_zoned_datetime(jiff::tz::TimeZone::UTC).datetime());
    }
    if let Ok(zdt) = s.parse::<jiff::ZonedDateTime>() {
        return Some(
            zdt.timestamp()
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .datetime(),
        );
    }
    parse_iso_datetime_preserving_written(s)
}

fn parse_iso_datetime_preserving_written(raw: &str) -> Option<jiff::civil::DateTime> {
    let s = raw.trim();
    if s.len() > ISO_DATE_LEN && s.as_bytes()[ISO_DATE_LEN] == b'T' {
        let date_part = &s[..ISO_DATE_LEN];
        if date_part.parse::<jiff::civil::Date>().is_ok() {
            if s.ends_with('Z') {
                if let Ok(ts) = s.parse::<jiff::Timestamp>() {
                    return Some(ts.to_zoned_datetime(jiff::tz::TimeZone::UTC).datetime());
                }
                return None;
            }
            if let Some(pos) = s[ISO_TIME_START..].find(['+', '-']) {
                let offset_idx = ISO_TIME_START + pos;
                if s.parse::<jiff::Timestamp>().is_ok() {
                    return s[..offset_idx].parse::<jiff::civil::DateTime>().ok();
                }
                return None;
            }
        }
    }
    if let Ok(dt) = s.parse::<jiff::civil::DateTime>() {
        return Some(dt);
    }
    if let Ok(d) = s.parse::<jiff::civil::Date>() {
        return Some(d.at(0, 0, 0, 0));
    }
    if let Ok(t) = s.parse::<jiff::civil::Time>() {
        return Some(jiff::civil::date(1970, 1, 1).at(
            t.hour(),
            t.minute(),
            t.second(),
            t.subsec_nanosecond(),
        ));
    }
    None
}

const ISO_DATE_LEN: usize = "YYYY-MM-DD".len();
const ISO_TIME_START: usize = ISO_DATE_LEN + 1;

const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const DAYS_LONG: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const HOURS_PER_HALF_DAY: i8 = 12;
const YEARS_PER_CENTURY: i16 = 100;
const AM: &str = "AM";
const PM: &str = "PM";

fn format_tr35_date(dt: &jiff::civil::DateTime, fmt: &str) -> String {
    let mut out = String::with_capacity(fmt.len() + 8);
    let bytes = fmt.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        out.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                out.push(bytes[i] as char);
                i += 1;
            }
            continue;
        }
        let ch = bytes[i];
        let mut run = 1;
        while i + run < bytes.len() && bytes[i + run] == ch {
            run += 1;
        }
        let m_idx = usize::try_from(dt.month().saturating_sub(1))
            .map_or(0, |m| m.min(MONTHS_SHORT.len() - 1));
        let wd_idx = usize::try_from(dt.weekday().to_monday_zero_offset())
            .map_or(0, |d| d.min(DAYS_SHORT.len() - 1));
        let hour24 = dt.hour();
        let hour12 = match hour24 % HOURS_PER_HALF_DAY {
            0 => HOURS_PER_HALF_DAY,
            h => h,
        };
        let am_pm = if hour24 < HOURS_PER_HALF_DAY { AM } else { PM };

        let piece: Cow<'static, str> = match (ch, run) {
            (b'y', 2) => format!("{:02}", dt.year().rem_euclid(YEARS_PER_CENTURY)).into(),
            (b'y', _) => format!("{:04}", dt.year()).into(),
            (b'M', 1) => dt.month().to_string().into(),
            (b'M', 2) => format!("{:02}", dt.month()).into(),
            (b'M', 3) => MONTHS_SHORT[m_idx].into(),
            (b'M', _) => MONTHS_LONG[m_idx].into(),
            (b'd', 1) => dt.day().to_string().into(),
            (b'd', _) => format!("{:02}", dt.day()).into(),
            (b'E', 4..) => DAYS_LONG[wd_idx].into(),
            (b'E', _) => DAYS_SHORT[wd_idx].into(),
            (b'h', 1) => hour12.to_string().into(),
            (b'h', _) => format!("{hour12:02}").into(),
            (b'H', 1) => hour24.to_string().into(),
            (b'H', _) => format!("{hour24:02}").into(),
            (b'm', 1) => dt.minute().to_string().into(),
            (b'm', _) => format!("{:02}", dt.minute()).into(),
            (b's', 1) => dt.second().to_string().into(),
            (b's', _) => format!("{:02}", dt.second()).into(),
            (b'a', _) => am_pm.into(),
            _ => char::from(ch).to_string().repeat(run).into(),
        };
        out.push_str(&piece);
        i += run;
    }
    out
}
