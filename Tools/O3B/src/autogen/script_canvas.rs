// SPDX-License-Identifier: Apache-2.0 OR MIT

use md5::{Digest, Md5};
use minijinja::Environment;

pub(super) fn configure(environment: &mut Environment<'_>) {
    // AzAutoGen's persistent type IDs use all 128 MD5 bits, including the version bits.
    environment.add_filter("createHashGuid", |value: &str| {
        let hash = Md5::digest(value.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<String>();
        format!(
            "{{{}-{}-{}-{}-{}}}",
            &hash[..8],
            &hash[8..12],
            &hash[12..16],
            &hash[16..20],
            &hash[20..]
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_nodeable_keeps_its_serialized_type_id() {
        let mut environment = Environment::new();
        configure(&mut environment);
        let template = environment
            .template_from_str("{{ 'DelayNodeable' | createHashGuid }}")
            .unwrap();
        assert_eq!(
            template.render(()).unwrap(),
            "{32C41074-B35E-DF94-AD36-E75684370F4A}"
        );
    }
}
