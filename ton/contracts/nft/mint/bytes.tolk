import "@stdlib/exotic-cells"

// Branches contain only references. Leaves are short byte snakes. Count
// logical visits (not unique cells) to also bound repeated subtrees.
fun reverseLeaves(root:cell): array<cell> {
    var pending: array<cell> = [];
    var leaves: array<cell> = [];
    pending.push(root);
    var visits = 0;
    while (pending.size() > 0) {
        val node = pending.pop();
        visits += 1;
        assert (visits <= 96) throw 410;
        var (s,exotic) = node.beginParseSpecial();
        assert (!exotic) throw 410;
        if (s.remainingBitsCount() == 0) {
            val refs = s.remainingRefsCount();
            assert (refs > 0) throw 410;
            repeat (refs) { pending.push(s.loadRef()); }
        } else {
            assert (node.depth() < 128 && leaves.size() < 64) throw 410;
            leaves.push(node);
        }
    }
    return leaves;
}

// Check storage framing, including the final slice of each leaf.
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
