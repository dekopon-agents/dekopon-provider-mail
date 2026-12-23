#![allow(clippy::expect_used)]

use dekopon_mail_provider::MailProvider;
use dekopon_provider_sdk_testkit::{ConformanceError, conformance};

#[test]
fn the_built_component_conforms() -> Result<(), ConformanceError> {
    let component = std::env::var_os("DEKOPON_PROVIDER_COMPONENT")
        .expect("DEKOPON_PROVIDER_COMPONENT must point at a freshly built component");
    conformance::<MailProvider>(component)
}
