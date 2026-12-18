import "@stdlib/exotic-cells"

// Storage framing, independent of validation budgets. Check every cell before
// using the raw TVM stack for hashing, including the final slice of a page.
fun partLength(root:cell):int {
    var c = root;
    var size = 0;
    while (true) {
        var (s,exotic) = c.beginParseSpecial();
        val n = s.remainingBitsCount();
        assert (!exotic && n > 0 && n%8 == 0) throw 410;
        size += n/8;
        if (s.remainingRefsCount() == 0) { return size; }
        assert (s.remainingRefsCount() == 1 && n == 1016) throw 410;
        c = s.loadRef();
    }
    throw 410;
}

// Every page has already been checked for canonical packing. TPOP visits the
// reversed roots in byte order. Leave each slice below the counter and tuple;
// HASHEXT consumes exactly the verified number, ignoring reference bits.
fun sha256Pages(reverse: array<cell>, cells:int, pages:int): uint256 asm """
  REPEAT:<{
    SWAP TPOP
    UNTIL:<{
      CTOS -ROT
      s2 PUSH SREFS
      IF:<{ s2 PUSH PLDREF 0 PUSHINT }>ELSE<{ -1 PUSHINT }>
    }>
    SWAP
  }>
  NIP
  HASHEXT_SHA256
"""
