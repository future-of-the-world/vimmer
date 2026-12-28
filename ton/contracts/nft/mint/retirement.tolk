// Retirement is final, unlike draining. Leave a live account for late
// callbacks and pin the destination even if a later contribution arrives.
struct (0x52455452) Retire { successor:address }

fun retirementTarget(body:slice,current:address?):address {
    val dest = Retire.fromSlice(body).successor;
    assert (dest.getWorkchain() == 0 && dest != contract.getAddress() &&
        (current == null || current! == dest)) throw 416;
    return dest;
}

fun migrate(dest:address,keep:coins,incoming:coins) {
    // Don't turn repeated administrative calls into self-funded transfers.
    assert (contract.getOriginalBalance() > keep + incoming) throw 412;
    reserveGramsOnBalance(keep,RESERVE_MODE_EXACT_AMOUNT);
    createMessage({dest,value:0,bounce:BounceMode.NoBounce})
        .send(SEND_MODE_CARRY_ALL_BALANCE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
}
