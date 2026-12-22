//! The map from the oldest step (99) to step 1451.7, which stays in force until 1456.

use super::*;

/// Where `kind` holds other data, in `schema`. Not written yet: nothing below
/// `chain::OLDEST_CONVERTIBLE` is converted, the oldest map known stands in for these steps.
pub(super) fn shape(kind: Kind, schema: Schema) -> Node {
    from_1456::shape(kind, schema)
}
