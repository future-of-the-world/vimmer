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
import "retirement"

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
    retry:bool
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
    authority:address  // primary admin or worker parent
    slot:uint8
    cursor:uint8
    pool:coins
    funded:map<uint8,uint32>
    successor:address?
}

// The same immutable code runs in both roles. Only a primary has a
// zero slot. The worker's address commits to its parent, release and slot.
const WORKERS = 3
const SEED = grams("0.02")
const PRIMARY_FLOOR = grams("0.04")
const YEAR = 31536000

struct (0x5844454c) Delegate {
    slot:uint8
    issuer:address
    seq:uint64
    payer:address
    expires:uint32
    seed:bool
    retry:bool
    art:cell
}
struct (0x4e455854) NextWorker { slot:uint8; issuer:address; expires:uint32; check:Cell<Check> }
struct (0x58444f4e) Report { slot:uint8; issuer:address; decision:Cell<Decision> }

fun Service.worker(self,slot:uint8):AutoDeployAddress {
    assert (self.slot == 0 && slot > 0 && slot <= WORKERS) throw 413;
    val data = Service {release:self.release,seq:0,active:0,reserved:0,jobs:[],
        authority:contract.getAddress(),slot,cursor:0,pool:0,funded:[],successor:null};
    return {stateInit:{code:contract.getCode(),data:data.toCell()}};
}

// The pool is an earmark within the primary balance. Never spend the
// protected primary balance or an outstanding job's cleanup allowance.
fun Service.available(self,balance:coins):coins {
    return min(self.pool,max(0,balance-PRIMARY_FLOOR-self.active*CLEANUP));
}

fun Service.overdue(self):int {
    var count = 0;
    var slot = 1;
    repeat (WORKERS) {
        val last = self.funded.get(slot);
        if (last.isFound && last.loadValue()+YEAR <= blockchain.now()) { count += 1; }
        slot += 1;
    }
    return count;
}

// Never report in-flight scan allowances as available operating funds.
fun Service.balances(self,base:coins):Cell<Balances> {
    val free = max(0,base-self.active*CLEANUP);
    val workers = self.available(base);
    return Balances {primary:free-workers,workers,due:self.overdue() > 0}.toCell();
}

fun Service.contribute(mutate self,base:coins,value:coins) {
    assert (self.slot == 0) throw 413;
    self.pool += value;
    val due = self.overdue();
    if (due > 0) {
        val (cells,_,_) = contract.getCode().calculateSizeStrict(512);
        val rent = calculateStorageFee(0,YEAR,(cells+8)*1023,cells+8);
        // Divide before iterating so earlier slots cannot starve the rest.
        // Partial payments advance only the period they actually cover.
        val share = self.available(base) / due;
        reserveGramsOnBalance(min(base,PRIMARY_FLOOR+self.active*CLEANUP),RESERVE_MODE_EXACT_AMOUNT);
        var slot = 1;
        repeat (WORKERS) {
            val last = self.funded.get(slot);
            if (last.isFound && last.loadValue()+YEAR <= blockchain.now()) {
                val age = blockchain.now()-last.loadValue();
                val amount = min(share,(age*rent+YEAR-1)/YEAR);
                if (amount >= grams("0.001")) {
                    self.funded.set(slot,last.loadValue()+min(age,amount*YEAR/rent));
                    self.pool -= amount;
                    createMessage({dest:self.worker(slot).calculateAddress(),value:amount,
                        bounce:BounceMode.NoBounce,body:createEmptyCell()}).send(0);
                }
            }
            slot += 1;
        }
    }
    contract.setData(self.toCell());
}

fun sendVerdict(dest:address,decision:Decision,value:coins,mode:int) {
    val service = Service.fromCell(contract.getData());
    if (service.slot == 0) {
        createMessage({dest,value,bounce:BounceMode.NoBounce,body:decision}).send(mode);
    } else {
        createMessage({dest:service.authority,value,bounce:BounceMode.NoBounce,
            body:Report {slot:service.slot,issuer:dest,decision:decision.toCell()}}).send(mode);
    }
}

// One alternate is permitted only on an explicit capacity refusal.
// Neither silence nor a bounce is a reason to run the same job twice.
fun Service.dispatch(mutate self,issuer:address,check:Check,expires:uint32,base:coins,prior:int) {
    val slot = 1 + (prior == 0 ? self.cursor as int : prior)%WORKERS;
    val seed = !self.funded.exists(slot);
    if (self.successor != null || blockchain.now() >= expires || (seed && self.available(base) < SEED)) {
        answer(issuer,check.seq,check.payer,blockchain.now() >= expires ? 417 : BUSY,null,base);
        return;
    }
    self.cursor = slot%WORKERS;
    var keep = base;
    if (seed) {
        self.funded.set(slot,blockchain.now());
        self.pool -= SEED;
        keep -= SEED;
    }
    contract.setData(self.toCell());
    reserveGramsOnBalance(keep,RESERVE_MODE_EXACT_AMOUNT);
    val task = Delegate {slot,issuer,seq:check.seq,payer:check.payer,expires,seed,retry:prior==0,art:check.art};
    createMessage({dest:self.worker(slot),value:0,bounce:BounceMode.RichBounceOnlyRootCell,body:task})
        .send(SEND_MODE_CARRY_ALL_BALANCE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
}

fun onBouncedMessage(in:InMessageBounced) {
    if (in.bouncedBody.preloadUint(32) != 0xfffffffe) { return; }
    var body = RichBounceBody.fromSlice(in.bouncedBody).originalBody.beginParse();
    if (body.loadUint(32) != 0x5844454c) { return; }
    var service = Service.fromCell(contract.getData());
    val slot = body.loadUint(8);
    assert (in.senderAddress == service.worker(slot).calculateAddress()) throw 413;
    val issuer = body.loadAddress();
    val seq = body.loadUint(64);
    val payer = body.loadAddress();
    body.skipBits(32); // original deadline
    var keep = contract.getOriginalBalance()-in.valueCoins;
    if (body.loadBool()) {
        val returned = min(SEED,in.valueCoins);
        service.funded.delete(slot);
        service.pool += returned;
        keep += returned;
        contract.setData(service.toCell());
    }
    answer(issuer,seq,payer,415,null,keep);
}

fun Service.refuse(mutate self,issuer:address,check:Check,expires:uint32,retry:bool,
                   error:int,base:coins,budget:coins) {
    if (error == BUSY && self.slot == 0 && budget >= grams("0.16")) {
        self.dispatch(issuer,check,expires,base,0);
    } else if (error == BUSY && self.slot != 0 && retry && budget >= grams("0.24")) {
        reserveGramsOnBalance(base,RESERVE_MODE_EXACT_AMOUNT);
        createMessage({dest:self.authority,value:0,bounce:BounceMode.NoBounce,
            body:NextWorker {slot:self.slot,issuer,expires,check:check.toCell()}})
            .send(SEND_MODE_CARRY_ALL_BALANCE);
    } else {
        answer(issuer,check.seq,check.payer,error,null,base);
    }
}

// Only the first checkpoint retains a cleanup allowance. All other
// balance (including other jobs' allowances) stays reserved on every send.
fun answer(dest:address,seq:uint64,payer:address,error:int,issue:cell?,base:coins) {
    reserveGramsOnBalance(base,RESERVE_MODE_EXACT_AMOUNT);
    var decision = Decision {seq,payer,code:error as uint32,issue};
    if (error == 0) {
        val service = Service.fromCell(contract.getData());
        if (service.slot == 0) { decision.balances = service.balances(base); }
    }
    sendVerdict(dest,decision,0,SEND_MODE_CARRY_ALL_BALANCE);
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
    sendVerdict(ticket.issuer,Decision {seq:ticket.seq,payer:ticket.payer,code:417,issue:null},CLEANUP,0);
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
        var indexCells:int;
        (scan,indexCells) = startCanvasScan(data.leaves.mustGet(0),data.size,data.leaves,data.count);
        // Framing checkpoints have no geometry. Reserve the entire scan
        // before any index grows and retain that reservation until completion.
        val cellsNeeded = ticket.cells + indexCells;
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

// Primary admissions have increasing deadlines. A delayed handoff or
// retry can reach a worker out of order. Inspect at most MAX_JOBS tickets
// there so an older deadline cannot hide behind a more recent one.
fun Service.oldest(self):(int,int) {
    var entry = self.jobs.findFirst();
    var (job,expires) = (0,0);
    while (entry.isFound) {
        val deadline = entry.loadValue().load().ticket.load().expires;
        if (job == 0 || deadline < expires) {
            job = entry.getKey();
            expires = deadline;
        }
        if (self.slot == 0) { break; }
        entry = self.jobs.iterateNext(entry);
    }
    return (job,expires);
}

struct (0x434c5345) CloseWorker {}
struct (0x434c5344) Closed { slot:uint8 }

// Pin the destination before contacting workers. A busy worker withholds
// acknowledgement; retry retirement after its last checkpoint. Never infer
// completion from silence or from the primary's local active count.
fun Service.retire(mutate self,body:slice,value:coins) {
    assert (self.active == 0 && self.jobs.isEmpty() && value >= ACTION_ALLOWANCE) throw 412;
    self.successor = retirementTarget(body,self.successor);
    self.pool = 0;
    contract.setData(self.toCell());
    if (self.funded.isEmpty()) {
        migrate(self.successor!,PRIMARY_FLOOR,value);
        return;
    }
    var slot = 1;
    repeat (WORKERS) {
        if (self.funded.exists(slot)) {
            createMessage({dest:self.worker(slot).calculateAddress(),value:grams("0.01"),
                bounce:BounceMode.Only256BitsOfBody,body:CloseWorker {}}).send(SEND_MODE_PAY_FEES_SEPARATELY);
        }
        slot += 1;
    }
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var service = Service.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    var base = max(0,contract.getOriginalBalance() - in.valueCoins);
    if (op == 0x52455452) {
        assert (service.slot == 0 && in.senderAddress == service.authority) throw 413;
        service.retire(in.body,in.valueCoins);
        return;
    }
    if (op == 0x434c5345) {
        assert (service.slot != 0 && in.senderAddress == service.authority) throw 413;
        assert (service.active == 0 && service.jobs.isEmpty()) throw 412;
        service.successor = service.authority;
        contract.setData(service.toCell());
        reserveGramsOnBalance(grams("0.005"),RESERVE_MODE_EXACT_AMOUNT);
        createMessage({dest:in.senderAddress,value:0,bounce:BounceMode.NoBounce,
            body:Closed {slot:service.slot}}).send(SEND_MODE_CARRY_ALL_BALANCE);
        return;
    }
    if (op == 0x434c5344) {
        val slot = Closed.fromSlice(in.body).slot;
        assert (service.successor != null && in.senderAddress == service.worker(slot).calculateAddress()) throw 413;
        if (!service.funded.exists(slot)) { return; }
        service.funded.delete(slot);
        contract.setData(service.toCell());
        if (service.funded.isEmpty()) {
            migrate(service.successor!,PRIMARY_FLOOR,0);
        }
        return;
    }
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
        catch (error) {
            // Capacity can be known only after a framing checkpoint. The
            // old job has already been removed, so no scan remains in flight.
            if (error == BUSY) {
                val art = Submission {id:ticket.id,content:data.content}.toCell();
                val draft = Draft {handle:ticket.name,art}.toCell();
                val check = Check {seq:ticket.seq,payer:ticket.payer,art:draft};
                service.refuse(ticket.issuer,check,ticket.expires,ticket.retry,error,base,in.valueCoins);
            } else {
                answer(ticket.issuer,ticket.seq,ticket.payer,error,null,base);
            }
        }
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
    if (op == 0x53574550) {
        // A timed-out Controller request can leave a checkpoint on an idle
        // worker. Contact funded slots only, from this message's budget.
        val msg = SweepWorkers.fromSlice(in.body);
        if (service.slot == 0) {
            assert (in.valueCoins >= grams("0.035")) throw 412;
            var slot = 1;
            repeat (WORKERS) {
                if (service.funded.exists(slot)) {
                    createMessage({dest:service.worker(slot).calculateAddress(),value:grams("0.01"),
                        bounce:BounceMode.NoBounce,body:msg}).send(0);
                }
                slot += 1;
            }
        } else {
            assert (in.senderAddress == service.authority) throw 413;
            val (job,deadline) = service.oldest();
            if (job != 0 && blockchain.now() >= deadline && base >= service.active*CLEANUP) {
                expire(mutate service,service.jobs.mustGet(job).load().ticket.load());
                base -= CLEANUP;
            }
        }
        reserveGramsOnBalance(base,RESERVE_MODE_EXACT_AMOUNT);
        change(msg.payer);
        return;
    }
    if (op == 0x504f4f4c) {
        if (service.successor == null) { service.contribute(base,in.valueCoins); }
        return;
    }
    if (op == 0x4e455854) {
        val next = NextWorker.fromSlice(in.body);
        assert (in.senderAddress == service.worker(next.slot).calculateAddress()) throw 413;
        service.dispatch(next.issuer,next.check.load(),next.expires,base,next.slot);
        return;
    }
    if (op == 0x58444f4e) {
        val report = Report.fromSlice(in.body);
        assert (in.senderAddress == service.worker(report.slot).calculateAddress()) throw 413;
        var decision = report.decision.load();
        if (decision.code == 0) { decision.balances = service.balances(base); }
        createMessage({dest:report.issuer,value:0,bounce:BounceMode.NoBounce,body:decision})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }
    assert (service.successor == null) throw 416;
    var issuer = in.senderAddress;
    var expires = blockchain.now()+LIFETIME;
    var retry = false;
    var check:Check;
    var budget = in.valueCoins;
    if (service.slot != 0) {
        assert (in.senderAddress == service.authority) throw 413;
        val msg = Delegate.fromSlice(in.body);
        assert (msg.slot == service.slot) throw 413;
        issuer = msg.issuer;
        expires = msg.expires;
        retry = msg.retry;
        if (msg.seed) {
            base += SEED;
            budget -= SEED;
        }
        check = Check {seq:msg.seq,payer:msg.payer,art:msg.art};
    } else {
        check = Check.fromSlice(in.body);
    }
    // Sweep at most one expired job per funded request.
    if (service.active > 0 && base >= service.active*CLEANUP && budget >= grams("0.09")) {
        val (job,deadline) = service.oldest();
        if (job != 0 && blockchain.now() >= deadline) {
            expire(mutate service,service.jobs.mustGet(job).load().ticket.load());
            base -= CLEANUP;
        }
    }
    try {
        assert (blockchain.now() < expires) throw 417;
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
        val ticket = Ticket {issuer,seq:check.seq,payer:check.payer,id:msg.id,name:mint.handle,
            job:service.seq+1,round:0,expires,retry,cells};
        validate(mutate service,ticket,mutate data,null,budget,base);
    } catch (error) {
        service.refuse(issuer,check,expires,retry,error,base,budget);
    }
}

// Unsigned migration plans compare the service role and its authority
// (Collection for Controllers); workers only return funds to their parent.
get fun get_migration():(int,address,bool) {
    val s = Service.fromCell(contract.getData());
    return (s.slot == 0 ? 0x56414c32 : 0,s.authority,s.successor != null);
}
get fun get_instance():int { return Service.fromCell(contract.getData()).release; }
get fun get_successor():address? { return Service.fromCell(contract.getData()).successor; }
get fun get_worker(slot:uint8):address {
    return Service.fromCell(contract.getData()).worker(slot).calculateAddress();
}

get fun get_pool():(int,int,coins,int,bool) {
    val service = Service.fromCell(contract.getData());
    var mask = 0;
    var slot = 1;
    repeat (WORKERS) {
        if (service.funded.exists(slot)) { mask |= 1<<(slot-1); }
        slot += 1;
    }
    return (service.slot,service.slot == 0 ? WORKERS : 0,service.pool,mask,service.successor != null);
}

get fun get_capacity():(int,int,int,int,int,int) {
    val service = Service.fromCell(contract.getData());
    val (oldest,expires) = service.oldest();
    return (service.active,MAX_JOBS,service.reserved,JOB_CELLS,oldest,expires);
}

get fun get_limits():(int,int) { return (CANVAS_BYTES,CANVAS_STROKES); }
