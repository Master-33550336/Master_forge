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
    "8653b939d0f984ffc8e429f582685a9310a4ec316e4966cd0215ccb6b8aad2ef",
    "9df69f2b059ee25a174241b83bf2f959b30441cff7b548f34e00ade82bc0d2a6",
    "5fa630ec070e4a33ae61058ab7507c2e84b35b2247f66533e543c70e0a54a7d5",
];
