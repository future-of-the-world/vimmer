// Permanent geometry ID, independent of VMA and TON serialization.
// Hash 126 raw bytes: prior digest, six MSB-first endpoint records, u8 count.
// The digest plus 0..5 pending records fits in one reference-free cell.
fun beginIdentity(): builder {
    return beginCell().storeUint("unique".sha256(),256);
}

fun appendStroke(mutate fold:builder,x:int,y:int,u:int,v:int) {
    fold.storeUint(x,31).storeUint(y,31).storeUint(u,31).storeUint(v,31);
    if (fold.bitsCount() == 1000) {
        val hash = fold.storeUint(6,8).toSlice().bitsHash();
        fold = beginCell().storeUint(hash,256);
    }
}

fun finishIdentity(fold:builder):uint256 {
    val n = (fold.bitsCount()-256)/124;
    if (n == 0) { return fold.toSlice().preloadUint(256); }
    var block = fold;
    repeat (6-n) { block.storeUint(0,124); }
    return block.storeUint(n,8).toSlice().bitsHash();
}
