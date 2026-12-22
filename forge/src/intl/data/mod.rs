// @generated
include!("datetime_patterns_date_gregorian_v1.rs.data");
include!("datetime_patterns_time_v1.rs.data");
include!("datetime_names_month_gregorian_v1.rs.data");
include!("datetime_names_dayperiod_v1.rs.data");
include!("datetime_names_weekday_v1.rs.data");
include!("decimal_symbols_v1.rs.data");
include!("locale_likely_subtags_language_v1.rs.data");
include!("timezone_names_locations_root_v1.rs.data");
include!("timezone_names_specific_short_v1.rs.data");
include!("datetime_patterns_glue_v1.rs.data");
include!("timezone_identifiers_iana_extended_v1.rs.data");
include!("locale_aliases_v1.rs.data");
include!("timezone_names_cities_root_v1.rs.data");
include!("timezone_names_generic_short_v1.rs.data");
include!("timezone_names_specific_long_v1.rs.data");
include!("decimal_digits_v1.rs.data");
include!("timezone_names_essentials_v1.rs.data");
include!("timezone_names_cities_override_v1.rs.data");
include!("timezone_periods_v1.rs.data");
include!("timezone_names_generic_long_v1.rs.data");
include!("timezone_identifiers_iana_core_v1.rs.data");
include!("timezone_names_standard_long_v1.rs.data");
include!("locale_likely_subtags_extended_v1.rs.data");
include!("datetime_names_year_gregorian_v1.rs.data");
include!("timezone_names_locations_override_v1.rs.data");
include!("locale_likely_subtags_script_region_v1.rs.data");
/// Marks a type as a data provider. You can then use macros like
/// `impl_core_helloworld_v1` to add implementations.
///
/// ```ignore
/// struct MyProvider;
/// const _: () = {
///     include!("path/to/generated/macros.rs");
///     make_provider!(MyProvider);
///     impl_core_helloworld_v1!(MyProvider);
/// }
/// ```
#[doc(hidden)]
#[macro_export]
macro_rules! __make_provider {
  ($ name : ty) => {
    #[clippy::msrv = "1.88"]
    impl $name {
      #[allow(dead_code)]
      pub(crate) const MUST_USE_MAKE_PROVIDER_MACRO: () = ();
    }
    icu_provider::marker::impl_data_provider_never_marker!($name);
  };
}
#[doc(inline)]
pub use __make_provider as make_provider;
/// This macro requires the following crates:
/// * `alloc`
/// * `icu_datetime`
/// * `icu_decimal`
/// * `icu_locale`
/// * `icu_locale_core`
/// * `icu_locale_fallback`
/// * `icu_pattern`
/// * `icu_provider`
/// * `icu_provider/baked`
/// * `icu_time`
/// * `zerotrie`
/// * `zerovec`
#[allow(unused_macros)]
macro_rules! impl_data_provider {
  ($ provider : ty) => {
    make_provider!($provider);
    impl_datetime_patterns_date_gregorian_v1!($provider);
    impl_datetime_patterns_time_v1!($provider);
    impl_datetime_names_month_gregorian_v1!($provider);
    impl_datetime_names_dayperiod_v1!($provider);
    impl_datetime_names_weekday_v1!($provider);
    impl_decimal_symbols_v1!($provider);
    impl_locale_likely_subtags_language_v1!($provider);
    impl_timezone_names_locations_root_v1!($provider);
    impl_timezone_names_specific_short_v1!($provider);
    impl_datetime_patterns_glue_v1!($provider);
    impl_timezone_identifiers_iana_extended_v1!($provider);
    impl_locale_aliases_v1!($provider);
    impl_timezone_names_cities_root_v1!($provider);
    impl_timezone_names_generic_short_v1!($provider);
    impl_timezone_names_specific_long_v1!($provider);
    impl_decimal_digits_v1!($provider);
    impl_timezone_names_essentials_v1!($provider);
    impl_timezone_names_cities_override_v1!($provider);
    impl_timezone_periods_v1!($provider);
    impl_timezone_names_generic_long_v1!($provider);
    impl_timezone_identifiers_iana_core_v1!($provider);
    impl_timezone_names_standard_long_v1!($provider);
    impl_locale_likely_subtags_extended_v1!($provider);
    impl_datetime_names_year_gregorian_v1!($provider);
    impl_timezone_names_locations_override_v1!($provider);
    impl_locale_likely_subtags_script_region_v1!($provider);
  };
}
