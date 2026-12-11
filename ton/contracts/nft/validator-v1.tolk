import "validator"
import "validation-messages"

// Stateless service. The caller, not a field supplied in Check, receives the verdict.
struct Ticket { issuer: address; payer: address; seq: uint64; id: uint256 }
struct (0x434f4e54) Continue { ticket: Cell<Ticket>; scan: Cell<Scan> }

fun answer(ticket: Ticket, code: int) {
    createMessage({dest:ticket.issuer, value:0, bounce:BounceMode.NoBounce,
        body:Verdict {seq:ticket.seq, payer:ticket.payer, id:ticket.id, code}})
        .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}
fun batch(ticket: Ticket, mutate scan: Scan, budget: coins) {
    assert (budget >= grams("0.075")) throw 412;
    if (scan.advance()) { answer(ticket,0); }
    else {
        createMessage({dest:contract.getAddress(), value:0, bounce:BounceMode.NoBounce,
            body:Continue {ticket:ticket.toCell(), scan:scan.toCell()}})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
    }
}
fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    if (in.body.preloadUint(32) == 0x434f4e54) {
        assert (in.senderAddress == contract.getAddress()) throw 413;
        val msg = Continue.fromSlice(in.body);
        val ticket = msg.ticket.load();
        var scan = msg.scan.load();
        try { batch(ticket,mutate scan,in.valueCoins); } catch (code) { answer(ticket,code); }
    } else {
        val msg = Check.fromSlice(in.body);
        var ticket = Ticket {issuer:in.senderAddress, payer:msg.payer, seq:msg.seq, id:0};
        try {
            val (id, size) = checkChain(msg.art);
            ticket.id = id;
            var scan = startScan(msg.art,size);
            batch(ticket,mutate scan,in.valueCoins);
        } catch (code) { answer(ticket,code); }
    }
}
get fun scratch_id(art: cell): uint256 { return validateVma(art); }
