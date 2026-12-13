//! Converts the estimated USD costs into the currency chosen in the config, and formats them.
//! The rate is entered by hand; nothing is fetched from the network.

/// Currency and the number of its units per US dollar.
#[derive(Clone, Debug, PartialEq)]
pub struct Money {
    /// ISO 4217 code, e.g. `USD`, `KRW`.
    pub currency: String,
    pub usd_rate: f64,
}

impl Money {
    /// Converts an estimate in USD into the configured currency.
    pub fn convert(&self, usd: f64) -> f64 {
        usd * self.usd_rate
    }

    /// Formats an estimated cost. Tokens without a known price are reported as a count, not as
    /// zero: the same wording the settings tab has always used.
    pub fn format(&self, usd: f64, unpriced_tokens: u64) -> String {
        match (usd > 0.0, unpriced_tokens > 0) {
            (false, true) => "단가 없음".to_owned(),
            (false, false) => self.amount(0.0),
            (true, unpriced) => {
                let amount = self.amount(self.convert(usd));
                if unpriced {
                    format!("{amount} · 일부 미확인")
                } else {
                    amount
                }
            }
        }
    }

    /// The bare amount with the currency's decimals, e.g. `$1.23`, `₩1,650`.
    pub fn amount(&self, value: f64) -> String {
        let decimals = self.decimals();
        let body = format!("{value:.decimals$}");
        let prefix = self.symbol();
        format!("{prefix}{}", group_thousands(&body))
    }

    /// Symbol written before the amount. Unknown codes are written as `CODE ` with a space.
    pub fn symbol(&self) -> String {
        match self.currency.as_str() {
            "USD" => "$".to_owned(),
            "KRW" => "₩".to_owned(),
            "JPY" => "¥".to_owned(),
            "EUR" => "€".to_owned(),
            "GBP" => "£".to_owned(),
            other => format!("{other} "),
        }
    }

    /// Currencies whose minor unit is not used in everyday prices are shown without decimals.
    pub fn decimals(&self) -> usize {
        match self.currency.as_str() {
            "KRW" | "JPY" => 0,
            _ => 2,
        }
    }
}

/// `1234567.8` -> `1,234,567.8`. Works on the already-formatted number so the rounding is kept.
fn group_thousands(number: &str) -> String {
    let (sign, rest) = match number.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", number),
    };
    let (int, frac) = match rest.split_once('.') {
        Some((int, frac)) => (int, Some(frac)),
        None => (rest, None),
    };
    let mut grouped = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    match frac {
        Some(frac) => format!("{sign}{grouped}.{frac}"),
        None => format!("{sign}{grouped}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn money(currency: &str, rate: f64) -> Money {
        Money {
            currency: currency.to_owned(),
            usd_rate: rate,
        }
    }

    #[test]
    fn converts_and_formats_usd_by_default() {
        let usd = money("USD", 1.0);
        assert_eq!(usd.format(1.5, 0), "$1.50");
        assert_eq!(usd.format(1.5, 3), "$1.50 · 일부 미확인");
        assert_eq!(usd.format(0.0, 3), "단가 없음");
        assert_eq!(usd.format(0.0, 0), "$0.00");
    }

    #[test]
    fn krw_has_no_decimals_and_thousands_separators() {
        let krw = money("KRW", 1_380.0);
        assert_eq!(krw.format(1.2345, 0), "₩1,704");
        assert_eq!(krw.amount(1_234_567.8), "₩1,234,568");
    }

    #[test]
    fn unknown_currency_uses_code_prefix() {
        assert_eq!(money("CHF", 0.9).format(10.0, 0), "CHF 9.00");
    }

    #[test]
    fn grouping_keeps_sign_and_fraction() {
        assert_eq!(group_thousands("-1234.50"), "-1,234.50");
        assert_eq!(group_thousands("999"), "999");
    }
}
