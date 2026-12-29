//! Values that the turns of a conversation hold together.

use super::Node;
use crate::keyed_hash::{self, Digest};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::{Borrow, BorrowMut};
use std::hash::Hash;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, OnceLock};

/// A value that costs nothing to clone. A change copies it first if anyone else still has it, so
/// look before you ask for `&mut`.
#[derive(Debug, Default)]
pub struct Shared<T>(Arc<Held<T>>);

#[derive(Debug, Default)]
struct Held<T> {
    value: T,
    digest: OnceLock<Digest>,
}

impl<T: Clone> Clone for Held<T> {
    /// Only a value that is about to change gets here, so its digest is of no use.
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            digest: OnceLock::new(),
        }
    }
}

impl<T: Clone> Shared<T> {
    pub fn into_inner(self) -> T {
        Arc::unwrap_or_clone(self.0).value
    }
}

impl<T: Hash> Shared<T> {
    /// The keyed hash of the value, which is computed once for everyone who has it.
    pub(crate) fn digest(&self) -> &Digest {
        self.0.digest.get_or_init(|| {
            let mut hasher = keyed_hash::hasher();
            self.0.value.hash(&mut hasher);
            keyed_hash::digest(&hasher)
        })
    }
}

impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self {
        Self(Arc::new(Held {
            value,
            digest: OnceLock::new(),
        }))
    }
}

impl From<Shared<Node>> for Node {
    fn from(node: Shared<Node>) -> Self {
        node.into_inner()
    }
}

impl<T> Borrow<T> for Shared<T> {
    fn borrow(&self) -> &T {
        self
    }
}

impl<T: Clone> BorrowMut<T> for Shared<T> {
    fn borrow_mut(&mut self) -> &mut T {
        self
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0.value
    }
}

impl<T: Clone> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        let held = Arc::make_mut(&mut self.0);
        held.digest.take();
        &mut held.value
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || **self == **other
    }
}

impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (**self).serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Shared<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self::from)
    }
}
