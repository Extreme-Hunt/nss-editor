use nss_syntax::parse;
use proptest::prelude::*;

proptest! {
  #![proptest_config(ProptestConfig::with_cases(2000))]
  #[test] fn any_input_is_lossless(s in "\\PC*") { prop_assert_eq!(parse(&s).syntax().to_string(), s); }
  #[test] fn nss_alphabet_is_lossless(s in "[a-z(){}\\[\\]='\"`@$#.,:\\-+*/!<>&|?\\\\ \n\t0-9]{0,200}") {
      prop_assert_eq!(parse(&s).syntax().to_string(), s);
  }
}
