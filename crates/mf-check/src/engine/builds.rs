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
    "010a5ac92caa274a0c5faffda08f48a6e7feda07441ef1ff5f186c21dccc8111",
    "22196b86d011d95aaa9def724919d3e7738d1e1839e7ea9012062d8c1c98f045",
    "69cd0f5d72880f0f83c7b418df2060c696b75923afdb1adbe0fe7d533c91b87c",
];
