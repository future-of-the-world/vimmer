import "bytes"
import "@stdlib/gas-payments"
import "../messages"
import "../validation-messages"
import "../validator"
import "../names"
import "types"
import "issuance"
import "validation"
import "scan"

// Internal scan index only. The content root, not this map, is installed.
struct Bundle {
    content:cell
    size:uint32
    count:uint16
    checked:uint16
    leaves:map<uint16,cell>
}
struct Ticket {
    issuer:address
    seq:uint64
    payer:address
    id:uint256
    name:cell
}
struct Job {
    ticket:Cell<Ticket>
    bundle:Cell<Bundle>
    scan:Cell<CanvasScan>?
}
struct Service {
    release:uint32
    seq:uint64
    jobs:map<uint64,Cell<Job>>
}

fun answer(dest:address,seq:uint64,payer:address,error:int,issue:cell?) {
    createMessage({dest,value:0,bounce:BounceMode.NoBounce,
        body:Decision {seq,payer,code:error as uint32,issue}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

fun checkpoint(mutate service:Service,ticket:Ticket,data:Bundle,scan:Cell<CanvasScan>?) {
    // All bytes are present from the start. Only authenticated self-messages
    // can advance a job, and only its number crosses the network per batch.
    service.seq += 1;
    service.jobs.set(service.seq,Job {ticket:ticket.toCell(),bundle:data.toCell(),scan}.toCell());
    contract.setData(service.toCell());
    createMessage({dest:contract.getAddress(),value:0,bounce:BounceMode.NoBounce,
        body:ContinueScan {job:service.seq}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

fun validate(mutate service:Service,ticket:Ticket,mutate data:Bundle,saved:Cell<CanvasScan>?,budget:coins) {
    assert (budget >= grams("0.09")) throw 412;
    var scan:CanvasScan;
    if (saved == null) {
        // Check a repeated leaf only once per batch, but count and hash every
        // occurrence. All but the last end on a full 127-byte cell.
        var seen:map<uint256,uint32> = [];
        while (data.checked < data.count && getGasConsumedAtTheMoment() < 560000) {
            val node = data.leaves.mustGet(data.checked);
            val entry = seen.get(node.hash());
            val size:int = entry.isFound ? entry.loadValue() as int : partLength(node);
            if (!entry.isFound) { seen.set(node.hash(),size as uint32); }
            data.checked += 1;
            assert (data.checked == data.count || size % 127 == 0) throw BAD_VMA;
            data.size += size;
            // At most 125 bits per vector or a tag and three u32 varints
            // per row, plus magic, vector opcode, count and widths.
            assert (data.size <= CANVAS_BYTES && data.size <= 11+16*CANVAS_STROKES) throw BAD_VMA;
        }
        // HASHEXT must see the whole logical stream in one invocation.
        // Leave room for traversal, hashing and saving another checkpoint.
        val cells = (data.size+126)/127;
        if (data.checked < data.count || getGasConsumedAtTheMoment()+cells*350 > 650000) {
            checkpoint(mutate service,ticket,data,null);
            return;
        }
        var reverse:array<cell> = [];
        var i = data.count;
        repeat (data.count) {
            i -= 1;
            reverse.push(data.leaves.mustGet(i));
        }
        assert (ticket.id == hashBytes(reverse,cells,data.count)) throw BAD_VMA;
        scan = startCanvasScan(data.leaves.mustGet(0),data.size,data.leaves,data.count);
    } else {
        scan = saved.load();
    }
    if (!scan.advance(data.leaves,data.count)) {
        checkpoint(mutate service,ticket,data,scan.toCell());
        return;
    }
    val cells = (data.size+126)/127;
    assert (budget >= grams("0.09") + cells*grams("0.0005")) throw 412;
    val art = Artwork {name:ticket.name,size:data.size,commitment:data.content.hash()}.toCell();
    // Count the Item data root and both of its subtrees together. A shared
    // cell pays rent once, even though its bytes are validated on every visit.
    val (physical,_,_) = beginCell().storeRef(art).storeRef(data.content).endCell().calculateSizeStrict(2560);
    val issue = Issue {request:ticket.seq,id:ticket.id,owner:ticket.payer,
        key:canonicalHandle(ticket.name).hash(),dataCells:physical,unit:0,artwork:art,
        content:data.content};
    answer(ticket.issuer,ticket.seq,ticket.payer,0,issue.toCell());
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var service = Service.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x5343414e) {
        assert (in.senderAddress == contract.getAddress()) throw 413;
        val n = ContinueScan.fromSlice(in.body).job;
        val job = service.jobs.mustGet(n,417).load();
        service.jobs.delete(n);
        contract.setData(service.toCell());
        val ticket = job.ticket.load();
        var data = job.bundle.load();
        try { validate(mutate service,ticket,mutate data,job.scan,in.valueCoins); }
        catch (error) { answer(ticket.issuer,ticket.seq,ticket.payer,error,null); }
        return;
    }
    val check = Check.fromSlice(in.body);
    try {
        val mint = Draft.fromCell(check.art);
        canonicalHandle(mint.handle);
        val msg = Submission.fromCell(mint.art);
        var reverse = reverseLeaves(msg.content);
        var data = Bundle {content:msg.content,size:0,count:0,checked:0,leaves:[]};
        while (reverse.size() > 0) {
            data.leaves.set(data.count,reverse.pop());
            data.count += 1;
        }
        val ticket = Ticket {issuer:in.senderAddress,seq:check.seq,payer:check.payer,id:msg.id,name:mint.handle};
        validate(mutate service,ticket,mutate data,null,in.valueCoins);
    } catch (error) {
        answer(in.senderAddress,check.seq,check.payer,error,null);
    }
}

get fun get_limits():(int,int) { return (CANVAS_BYTES,CANVAS_STROKES); }
