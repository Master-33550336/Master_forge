//! Digests only, and no rule. They are worked out from every other source of
//! this checker by `j2/tests/identity.rs`, which also prints a changed value.

/// Each judge library with the libraries below it and the pinned packages.
pub(super) const LIBRARIES: [&str; 3] = [
    "c4cfe6e0fbd1d23fe5e87bcb1898aa34d1d50074c576e64cae2b45f13b0069d0",
    "d51ec38b6edfa28fa232cf4cf9b6a455760f623c7ab2ddd60e04ec812aa4ebf7",
    "3d36af383bf509248b72322f7629b9faf73c5eaec3b7e9ecd2423429998d2e2a",
];

/// Each library together with the front of the checker. The front computes
/// numbers, scopes and positions, so a change to it is a new build as well.
pub(super) const BUILDS: [&str; 3] = [
    "c8159ac8f73bcc0f3cc52d2d7787679d163dfc6eda1077a0bd29c253540cc3cd",
    "2bccfbf1c6fc8ae375e7439d1dbfeca3279fd1d34b9e130ed612218b30573192",
    "682ba580432af50717f1ff212c0277a5a1c48d3b2be319db1c2557b534530f29",
];
