//! armdsp — port of bsnes' ARM7TDMI core (`processor/arm7tdmi`) and the
//! ST018 coprocessor glue (`sfc/coprocessor/armdsp`).

#![allow(clippy::too_many_arguments, clippy::identity_op)]

pub mod arm7tdmi;
mod armdsp;

pub use crate::arm7tdmi::{Arm7tdmi, Arm7tdmiState, Psr};
pub use crate::armdsp::{ArmDsp, BootState, Bridge, Buffer};
