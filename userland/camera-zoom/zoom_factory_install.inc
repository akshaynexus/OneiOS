// SPDX-License-Identifier: MIT
// Caller holds installLock and has validated the declaring method and ABI.
// Never reclaim the factory if a later hook or category changes its IMP:
// they may already use hookedZoomPoints as their continuation. Replacing
// originalZoomPoints with that implementation would recurse back into us.
static bool installZoomPointFactoryOnce(Method method)
{
    if (atomic_load_explicit(&originalZoomPoints, memory_order_acquire)) return false;
    IMP original = method ? method_getImplementation(method) : NULL;
    if (!original || original == (IMP)hookedZoomPoints) return false;
    // Publish the immutable continuation before any caller reaches our hook.
    atomic_store_explicit(&originalZoomPoints, (ZoomPointsIMP)original, memory_order_release);
    method_setImplementation(method, (IMP)hookedZoomPoints);
    return true;
}
