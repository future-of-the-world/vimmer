struct (0x4e43484b) CheckName { seq: uint64; payer: address; handle: cell }
struct (0x4e444f4e) NameVerdict { seq: uint64; payer: address; code: uint32 }
struct (0x4e504c2b) RegisterNamePolicy { version: uint32; validator: address }
struct (0x4e504c21) ActivateNamePolicy { version: uint32 }

// Stable identity envelope, independent of the selected admission policy.
fun canonicalHandle(raw: cell): cell {
    var s = raw.beginParse();
    val bits = s.remainingBitsCount();
    assert (bits >= 8 && bits <= 512 && bits % 8 == 0 && s.remainingRefsCount() == 0) throw 418;
    var b = beginCell();
    repeat (bits / 8) {
        val c = s.loadUint(8);
        assert (c >= 33 && c <= 126) throw 418;
        b.storeUint(c >= 65 && c <= 90 ? c+32 : c,8);
    }
    return b.endCell();
}
