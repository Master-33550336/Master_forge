//! Digests only, and no rule. They are worked out from every other source of
//! this checker by `j2/tests/identity.rs`, which also prints a changed value.

/// Each judge library with the libraries below it and the pinned packages.
pub(super) const LIBRARIES: [&str; 3] = [
    "c4cfe6e0fbd1d23fe5e87bcb1898aa34d1d50074c576e64cae2b45f13b0069d0",
    "d51ec38b6edfa28fa232cf4cf9b6a455760f623c7ab2ddd60e04ec812aa4ebf7",
    "8fe42b05b8c07e713e133eb49f9e55bc8e67f2c8516a5089c3687f84b6780b13",
];

/// Each library together with the front of the checker. The front computes
/// numbers, scopes and positions, so a change to it is a new build as well.
pub(super) const BUILDS: [&str; 3] = [
    "c8159ac8f73bcc0f3cc52d2d7787679d163dfc6eda1077a0bd29c253540cc3cd",
    "2bccfbf1c6fc8ae375e7439d1dbfeca3279fd1d34b9e130ed612218b30573192",
    "cc93e0d4bee25b33040c3e544a9af7363cc630c211767db8738967d30765ba83",
];
