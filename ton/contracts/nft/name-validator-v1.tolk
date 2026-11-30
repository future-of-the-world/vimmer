import "names"

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    val msg = CheckName.fromSlice(in.body);
    var s = msg.handle.beginParse();
    val bits = s.remainingBitsCount();
    var valid = s.remainingRefsCount() == 0 && bits >= 40 && bits <= 256 && bits % 8 == 0;
    if (valid) {
        var first = true;
        repeat (bits / 8) {
            val ch = s.loadUint(8);
            valid = valid && ((ch >= 97 && ch <= 122) || (!first && ((ch >= 48 && ch <= 57) || ch == 95)));
            first = false;
        }
    }
    createMessage({dest:in.senderAddress, value:0, bounce:BounceMode.NoBounce,
        body:NameVerdict {seq:msg.seq, payer:msg.payer, code:valid ? 0 : 418}})
        .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}
