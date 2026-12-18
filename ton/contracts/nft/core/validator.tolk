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
// Bound both the jobs dictionary and all reachable job data. The remaining
// 5536 cells of the basechain account limit cover code and service state.
const MAX_JOBS = 32
const JOB_CELLS = 60000
const LIFETIME = 3600
const CLEANUP = grams("0.02")
const BUSY = 429

struct Ticket {
    issuer:address
    seq:uint64
    payer:address
    id:uint256
    name:cell
    job:uint64
    round:uint32
    expires:uint32
    cells:uint16
}
struct Job {
    ticket:Cell<Ticket>
    bundle:Cell<Bundle>
    scan:Cell<CanvasScan>?
}
struct Service {
    release:uint32
    seq:uint64
    active:uint8
    reserved:uint16
    jobs:map<uint64,Cell<Job>>
}

// Only the first checkpoint retains a cleanup allowance. All other
// balance (including other jobs' allowances) stays reserved on every send.
fun answer(dest:address,seq:uint64,payer:address,error:int,issue:cell?,base:coins) {
    reserveGramsOnBalance(base,RESERVE_MODE_EXACT_AMOUNT);
    createMessage({dest,value:0,bounce:BounceMode.NoBounce,
        body:Decision {seq,payer,code:error as uint32,issue}}).send(SEND_MODE_CARRY_ALL_BALANCE);
}

fun removeJob(mutate service:Service,ticket:Ticket) {
    service.jobs.delete(ticket.job);
    service.active -= 1;
    service.reserved -= ticket.cells;
    contract.setData(service.toCell());
}

fun expire(mutate service:Service,ticket:Ticket) {
    assert (blockchain.now() >= ticket.expires) throw 417;
    removeJob(mutate service,ticket);
    // Only the recorded issuer receives the decision. Send mode 0
    // takes its forwarding fees from the job's cleanup allowance.
    createMessage({dest:ticket.issuer,value:CLEANUP,bounce:BounceMode.NoBounce,
        body:Decision {seq:ticket.seq,payer:ticket.payer,code:417,issue:null}}).send(0);
}

fun checkpoint(mutate service:Service,ticket:Ticket,data:Bundle,scan:Cell<CanvasScan>?,base:coins) {
    assert (service.active < MAX_JOBS && service.reserved + ticket.cells <= JOB_CELLS) throw BUSY;
    var next = ticket;
    if (next.round == 0) { service.seq = next.job; }
    next.round += 1;
    service.active += 1;
    service.reserved += next.cells;
    service.jobs.set(next.job,Job {ticket:next.toCell(),bundle:data.toCell(),scan}.toCell());
    contract.setData(service.toCell());
    reserveGramsOnBalance(base+CLEANUP,RESERVE_MODE_EXACT_AMOUNT);
    createMessage({dest:contract.getAddress(),value:0,bounce:BounceMode.NoBounce,
        body:ContinueScan {job:next.job,round:next.round,payer:next.payer}}).send(SEND_MODE_CARRY_ALL_BALANCE);
}

fun validate(mutate service:Service,original:Ticket,mutate data:Bundle,saved:Cell<CanvasScan>?,budget:coins,base:coins) {
    var ticket = original;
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
            checkpoint(mutate service,ticket,data,null,base);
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
        // Framing checkpoints have no geometry. Reserve the entire scan
        // before any index grows and retain that reservation until completion.
        val cellsNeeded = ticket.cells + scan.indexCells(data.size);
        assert (service.reserved + cellsNeeded <= JOB_CELLS) throw BUSY;
        ticket.cells = cellsNeeded;
    } else {
        scan = saved.load();
    }
    if (!scan.advance(data.leaves,data.count)) {
        checkpoint(mutate service,ticket,data,scan.toCell(),base);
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
    answer(ticket.issuer,ticket.seq,ticket.payer,0,issue.toCell(),base);
}

// If prolonged inactivity has consumed even the cleanup allowances,
// never draw down another job to make the current one whole.
fun retained(balance:coins, remaining:int):coins {
    return min(balance,max(balance-CLEANUP,remaining*CLEANUP));
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var service = Service.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    var base = max(0,contract.getOriginalBalance() - in.valueCoins);
    if (op == 0x5343414e) {
        assert (in.senderAddress == contract.getAddress()) throw 413;
        val msg = ContinueScan.fromSlice(in.body);
        val entry = service.jobs.get(msg.job);
        if (!entry.isFound) {
            // A delayed self-message can still hold most of the allowance.
            // After a sweep there is no work left, only change for the payer.
            returnMessageFunds(msg.payer);
            return;
        }
        val job = entry.loadValue().load();
        val ticket = job.ticket.load();
        assert (msg.round == ticket.round && msg.payer == ticket.payer) throw 417;
        removeJob(mutate service,ticket);
        base = retained(base,service.active);
        if (blockchain.now() >= ticket.expires) {
            answer(ticket.issuer,ticket.seq,ticket.payer,417,null,base);
            return;
        }
        var data = job.bundle.load();
        try { validate(mutate service,ticket,mutate data,job.scan,in.valueCoins,base); }
        catch (error) { answer(ticket.issuer,ticket.seq,ticket.payer,error,null,base); }
        return;
    }
    if (op == 0x45585052) {
        assert (in.valueCoins >= ACTION_ALLOWANCE) throw 412;
        val n = ExpireScan.fromSlice(in.body).job;
        val ticket = service.jobs.mustGet(n,417).load().ticket.load();
        expire(mutate service,ticket);
        // Only explicit cleanup may cover a shortfall from the caller's
        // attachment. Return all unused funds to the caller.
        reserveGramsOnBalance(retained(base,service.active),RESERVE_MODE_EXACT_AMOUNT);
        change(in.senderAddress);
        return;
    }
    val check = Check.fromSlice(in.body);
    // Job numbers are assigned at admission and never change. With a fixed
    // lifetime the first key is always the earliest deadline. Sweep at most
    // one per funded request, so cleanup never loops over an arbitrary queue.
    val first = service.jobs.findFirst();
    if (first.isFound && base >= service.active*CLEANUP && in.valueCoins >= grams("0.09")) {
        val oldest = first.loadValue().load().ticket.load();
        if (blockchain.now() >= oldest.expires) {
            expire(mutate service,oldest);
            base -= CLEANUP;
        }
    }
    try {
        assert (service.active < MAX_JOBS) throw BUSY;
        val mint = Draft.fromCell(check.art);
        canonicalHandle(mint.handle);
        val msg = Submission.fromCell(mint.art);
        var reverse = reverseLeaves(msg.content);
        var data = Bundle {content:msg.content,size:0,count:0,checked:0,leaves:[]};
        while (reverse.size() > 0) {
            data.leaves.set(data.count,reverse.pop());
            data.count += 1;
        }
        // Count the actual graph even before all byte snakes are checked.
        // Each leaf dictionary entry costs at most two cells. The fixed
        // allowance covers job map edges, ticket/name, bundle, scan and cursor.
        val (physical,_,_) = msg.content.calculateSizeStrict(2560);
        val cells = physical + 2*data.count + 12;
        assert (service.reserved + cells <= JOB_CELLS) throw BUSY;
        val ticket = Ticket {issuer:in.senderAddress,seq:check.seq,payer:check.payer,id:msg.id,name:mint.handle,
            job:service.seq+1,round:0,expires:blockchain.now()+LIFETIME,cells};
        validate(mutate service,ticket,mutate data,null,in.valueCoins,base);
    } catch (error) {
        answer(in.senderAddress,check.seq,check.payer,error,null,base);
    }
}

get fun get_capacity():(int,int,int,int,int,int) {
    val service = Service.fromCell(contract.getData());
    val first = service.jobs.findFirst();
    val expires = first.isFound ? first.loadValue().load().ticket.load().expires as int : 0;
    return (service.active,MAX_JOBS,service.reserved,JOB_CELLS,first.isFound ? first.getKey() as int : 0,expires);
}

get fun get_limits():(int,int) { return (CANVAS_BYTES,CANVAS_STROKES); }
