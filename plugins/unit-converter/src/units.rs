//! SPDX-License-Identifier: EUPL-1.2
//! Independent local unit conversion inspired by Velacord Unit Converter.

pub(crate) const MAX_BYTES: usize = 16_384;
const MAX_RESULTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
   Km,
   Mi,
   Kg,
   Lb,
   Cm,
   In,
   C,
   F,
   Meter,
   Ft,
}

impl Unit {
   fn parse(s: &str) -> Option<Self> {
      Some(
         match s.trim_end_matches('.').to_ascii_lowercase().as_str() {
            "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Self::Km,
            "mi" | "mile" | "miles" => Self::Mi,
            "kg" | "kilogram" | "kilograms" => Self::Kg,
            "lb" | "lbs" | "pound" | "pounds" => Self::Lb,
            "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Self::Cm,
            "inch" | "inches" => Self::In,
            "°c" | "celsius" => Self::C,
            "°f" | "fahrenheit" => Self::F,
            "meter" | "meters" | "metre" | "metres" => Self::Meter,
            "ft" | "foot" | "feet" => Self::Ft,
            _ => return None,
         },
      )
   }
   fn label(self) -> &'static str {
      match self {
         Self::Km => "km",
         Self::Mi => "mi",
         Self::Kg => "kg",
         Self::Lb => "lb",
         Self::Cm => "cm",
         Self::In => "in",
         Self::C => "°C",
         Self::F => "°F",
         Self::Meter => "m",
         Self::Ft => "ft",
      }
   }
   fn convert(self, n: f64) -> (f64, Self) {
      match self {
         Self::Km => (n / 1.609344, Self::Mi),
         Self::Mi => (n * 1.609344, Self::Km),
         Self::Kg => (n / 0.45359237, Self::Lb),
         Self::Lb => (n * 0.45359237, Self::Kg),
         Self::Cm => (n / 2.54, Self::In),
         Self::In => (n * 2.54, Self::Cm),
         Self::C => (n * 9.0 / 5.0 + 32.0, Self::F),
         Self::F => ((n - 32.0) * 5.0 / 9.0, Self::C),
         Self::Meter => (n / 0.3048, Self::Ft),
         Self::Ft => (n * 0.3048, Self::Meter),
      }
   }
}

fn trim(s: &str) -> &str {
   s.trim_matches(['(', ')', '[', ']', ',', ';', ':', '!', '?'])
}
fn split_number(s: &str) -> Option<(f64, &str)> {
   let boundary = s
      .char_indices()
      .find(|(_, ch)| !ch.is_ascii_digit() && !matches!(ch, '+' | '-' | '.'))
      .map_or(s.len(), |(index, _)| index);
   let n: f64 = s[..boundary].parse().ok()?;
   (n.is_finite() && n.abs() <= 1e9).then_some((n, &s[boundary..]))
}
fn number(n: f64) -> String {
   if n == 0.0 {
      return "0".into();
   }
   if n.abs() < 0.0005 {
      return format!("{n:.3e}");
   }
   format!("{n:.3}")
      .trim_end_matches('0')
      .trim_end_matches('.')
      .to_owned()
}

/// Scan whitespace-delimited numeric quantities only; never evaluate expressions
/// or infer ambiguous bare units such as m, in, c, and f.
pub(crate) fn conversions(text: &str) -> Option<Vec<String>> {
   if text.len() > MAX_BYTES {
      return None;
   }
   let mut tokens = text.split_whitespace().map(trim).peekable();
   let mut out = Vec::new();
   while let Some(token) = tokens.next() {
      let Some((n, suffix)) = split_number(token) else {
         continue;
      };
      let unit = if suffix.is_empty() {
         let Some(unit) = tokens.peek().and_then(|next| Unit::parse(next)) else {
            continue;
         };
         tokens.next();
         unit
      } else {
         let Some(unit) =
            Unit::parse(suffix).or_else(|| suffix.eq_ignore_ascii_case("in").then_some(Unit::In))
         else {
            continue;
         };
         unit
      };
      if out.len() == MAX_RESULTS {
         return None;
      }
      let (converted, target) = unit.convert(n);
      out.push(format!(
         "{} {} = {} {}",
         number(n),
         unit.label(),
         number(converted),
         target.label()
      ));
   }
   Some(out)
}

#[cfg(test)]
mod tests {
   use super::*;
   #[test]
   fn known_distance_mass_and_temperature() {
      assert_eq!(
         conversions("10 km 1mi 2.54cm 1lb 32°F -40°C").unwrap(),
         [
            "10 km = 6.214 mi",
            "1 mi = 1.609 km",
            "2.54 cm = 1 in",
            "1 lb = 0.454 kg",
            "32 °F = 0 °C",
            "-40 °C = -40 °F"
         ]
      );
   }
   #[test]
   fn accepts_decimal_and_punctuation() {
      assert_eq!(
         conversions("(0.5 kg), 2 feet. 12in").unwrap(),
         ["0.5 kg = 1.102 lb", "2 ft = 0.61 m", "12 in = 30.48 cm"]
      );
      assert_ne!(conversions("0.00001kg").unwrap()[0], "0 kg = 0 lb");
   }
   #[test]
   fn rejects_ambiguous_invalid_or_nonfinite() {
      assert!(
         conversions("5 in 10 m 20 c NaN kg inf km 1e9mi 999999999999kg 1.2.3km 1+2kg")
            .unwrap()
            .is_empty()
      );
   }
   #[test]
   fn bounded_and_does_not_truncate_silently() {
      assert!(conversions(&"x".repeat(MAX_BYTES + 1)).is_none());
      assert!(conversions(&"1km ".repeat(MAX_RESULTS + 1)).is_none());
      assert_eq!(
         conversions(&"1km ".repeat(MAX_RESULTS)).unwrap().len(),
         MAX_RESULTS
      );
   }
}
