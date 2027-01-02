import "@stdlib/gas-payments"
import "../validator"
import "identity"

// Match the browser's canonical VMA budgets, not the legacy Check service.
const CANVAS_BYTES = 262144
const CANVAS_STROKES = 32768

const AXES = 1
const DOTS = 2
const SHORT = 4
const SEPARATE = 8
const HAS_VECTORS = 16
const MAX_WORK = CANVAS_STROKES * 20 + 4

fun putRecord(mutate dst:builder,x:int,y:int,u:int,v:int):void
    asm(v u y x dst) "31 STU" "31 STU" "31 STU" "31 STU"

fun emit(mutate dst:builder,x:int,y:int,u:int,v:int) {
    putRecord(mutate dst,x,y,u,v);
    if (dst.bitsCount() == 1000) {
        val hash = dst.storeUint(6,8).toSlice().bitsHash();
        dst = beginCell().storeUint(hash,256);
    }
}

@inline
fun slope(dx:int,dy:int):uint63 {
    var result = VERTICAL;
    if (dx!=0) {
        var n=dx;
        var m=abs(dy);
        while (m!=0) {
            (n,m)=(m,n%m);
        }
        result = ((dx/n)<<32) | (dy/n+MAX_COORD);
    }
    return result;
}

fun nextVarint(mutate s: slice, mutate leaf: uint16, leaves: map<uint16, cell>): int {
    // A u32 fits in five bytes. Keep repeated extended row coordinates
    // on the local slice; only the last four bytes need boundary checks.
    if (s.remainingBitsCount() >= 40) {
        var b = s.loadUint(8);
        if (b < 128) { return b; }
        var n = b & 127;
        var shift = 7;
        while (true) {
            b = s.loadUint(8);
            assert (shift < 28 || b < 16) throw BAD_VMA;
            n |= (b & 127) << shift;
            if (b < 128) {
                assert (b != 0) throw BAD_VMA;
                return n;
            }
            shift += 7;
        }
    }
    var n = 0;
    var shift = 0;
    while (shift <= 28) {
        if (s.isEmpty()) {
            leaf += 1;
            s = leaves.mustGet(leaf, BAD_VMA).beginParse();
        }
        val b = byte(mutate s);
        assert (shift != 28 || b < 16) throw BAD_VMA;
        n |= (b & 127) << shift;
        if (b < 128) {
            assert (shift == 0 || b != 0) throw BAD_VMA;
            return n;
        }
        shift += 7;
    }
    throw BAD_VMA;
}

// A field group is at most 125 bits. Only the very last cell may be
// short; one transition suffices even at a leaf boundary.
fun part(mutate s: slice, mutate leaf: uint16, leaves: map<uint16, cell>, n: int): int {
    if (n == 0) {
        return 0;
    }
    val k = s.remainingBitsCount();
    if (k >= n) {
        return s.loadUint(n);
    }
    val head = k == 0 ? 0 : s.loadUint(k);
    if (s.isEmpty()) {
        leaf += 1;
        s = leaves.mustGet(leaf, BAD_VMA).beginParse();
    } else {
        s = s.loadRef().beginParse();
    }
    // A truncated stream can end in a short cell before the group does.
    assert (s.remainingBitsCount() >= n-k) throw BAD_VMA;
    return (head<<(n-k))|s.loadUint(n-k);
}

fun bits(n: int): int asm "UBITSIZE"
fun bytesFor(n: int): int {
    val z = (n<<1)^(n>>255);
    return 1+(bits(z>>7)+6)/7;
}
fun stepCost(b: int, a: int): int {
    return bytesFor((a>>31)-(b>>31))+bytesFor((a&MAX_COORD)-(b&MAX_COORD));
}

// Rows arrive in Y order but the work bound charges signed offsets in
// X order. Inserting a start splits the edge to its successor. At a shared
// start the additional offset is zero in both components.
fun addCost(mutate known: map<uint64, bool>, x: int, y: int, u: int, v: int): int {
    val p = (x<<31)|y;
    val geometry = bytesFor(u)+bytesFor(v);
    if (known.exists(p)) {
        return geometry+2;
    }
    val prior = known.findKeyLess(p);
    val next = known.findKeyGreater(p);
    val prev: int = prior.isFound ? prior.getKey() as int : 0;
    var cost = geometry+stepCost(prev, p);
    if (next.isFound) {
        cost += stepCost(p, next.getKey())-stepCost(prev, next.getKey());
    }
    known.set(p, true);
    return cost;
}

// Four references at most, including the saved partial slice. All state
// is local to this validator; the item retains only the original bytes.
struct CanvasScan {
    dotBudget: uint32
    cursor: cell
    ends: map<uint158, uint31>
    extra: map<uint16, slice>
    // Either positions for the row budget, or directions at one shared
    // start in column mode. These modes never need both sets.
    known: map<uint64, bool>
    x: uint31
    y: uint31
    count: uint16
    workLeft: uint32
    leaf: uint16
    touchesX: bool
    touchesY: bool
    flags: uint5
    remain: uint16
    widths: uint24
    used: uint125
    prev: int126
    separated: bool
    allAxes: bool
    seenDot: bool
    firstX: uint31
    firstLen: uint31
    started: bool
    dotPending: bool
    dotAfter: uint16
    points: uint249
    afterColumn: bool
    columnDots: uint4
}

// Sorted by supporting line then interval start. Earlier intervals on
// the same line cannot overlap, so the predecessor is sufficient.
fun covers(ends: map<uint158, uint31>, x: int, y: int, dir: uint63): bool {
    val key = lineKey(x, y, dir);
    val t = dir == VERTICAL ? y : x;
    val last = ends.findKeyLessOrEqual((key<<31)|t);
    return last.isFound && (last.getKey()>>31) == key && last.loadValue() >= t;
}

// Read one horizontal instruction. The bounded lookahead and normal
// scan must agree on every predictor, extension and coordinate.
@inline
fun span(mutate s: slice, mutate leaf: uint16, leaves: map<uint16, cell>,
         mutate x: int, mutate y: int, mutate firstX: int, mutate firstLen: int, started: bool): int {
    // Same row: positive gap from the previous end. Next row: predict
    // from the first span of the previous row. Skipped rows reset both.
    val tag = s.loadUint(8);
    var len: int;
    if (tag < 192) {
        assert (started) throw BAD_VMA;
        x += tag >= 176 ? 12+nextVarint(mutate s, mutate leaf, leaves) : 1+(tag>>4);
        len = tag&15;
        if (len == 15) {
            len += nextVarint(mutate s, mutate leaf, leaves);
        }
    } else {
        y += started ? 1 : 0;
        if (tag == 255) {
            val gap = s.remainingBitsCount()>=8 && s.preloadUint(8)<128 ? s.loadUint(8) : nextVarint(mutate s, mutate leaf, leaves);
            y += 1+(gap>>1);
            if ((gap&1) == 0) {
                val b = s.remainingBitsCount()>=8 ? s.loadUint(8) : part(mutate s, mutate leaf, leaves, 8);
                x = b>>4;
                len = b&15;
            } else {
                if (s.remainingBitsCount()>=16 && (s.preloadUint(16)&0x8080)==0) {
                    x = s.loadUint(8);
                    len = s.loadUint(8);
                } else if (s.remainingBitsCount()>=24 && (s.preloadUint(24)&0x808080)==0x800000) {
                    val lo = s.loadUint(8)&127;
                    val hi = s.loadUint(8);
                    assert (hi!=0) throw BAD_VMA;
                    x = lo|(hi<<7);
                    len = s.loadUint(8);
                } else {
                    x = nextVarint(mutate s,mutate leaf,leaves);
                    len = nextVarint(mutate s,mutate leaf,leaves);
                }
                assert (x >= 16 || len >= 16) throw BAD_VMA;
            }
        } else if (tag >= 224) {
            assert (tag < 254) throw BAD_VMA;
            x = firstX+zigzag((tag-224)/6);
            len = firstLen+zigzag((tag-224)%6);
        } else {
            val dx = tag == 223 ? 31+nextVarint(mutate s, mutate leaf, leaves) : tag-192;
            val dl = s.remainingBitsCount()>=8 && s.preloadUint(8)<128 ? s.loadUint(8) : nextVarint(mutate s, mutate leaf, leaves);
            assert ((dx >= 5 || dl >= 6) && dx<4294967296) throw BAD_VMA;
            x = firstX+zigzag(dx);
            len = firstLen+zigzag(dl);
        }
        // A signed OR retains the sign bit of either invalid coordinate.
        assert ((x|len)>=0) throw BAD_VMA;
        firstX = x;
        firstLen = len;
    }
    assert (((x+len)|y) <= MAX_COORD) throw BAD_VMA;
    return len;
}

// The verified byte tree ends in a short snake, possibly a single
// partial cell. A suffix of <=64 bytes occupies at most two cells.
fun rowSuffix(leaves: map<uint16, cell>, total: int, width: int): slice {
    var last = leaves.mustGet(total-1);
    var prior = last;
    while (last.depth() > 0) {
        prior = last;
        last = last.beginParse().loadRef();
    }
    val tail = last.beginParse();
    val missing = width - tail.remainingBitsCount();
    if (missing <= 0) { return tail.getLastBits(width); }
    if (prior.depth() == 0) {
        prior = leaves.mustGet(total-2, BAD_VMA);
        while (prior.depth() > 0) { prior = prior.beginParse().loadRef(); }
    }
    var prefix = prior.beginParse();
    prefix.skipBits(1016-missing);
    return beginCell().storeSlice(prefix.loadBits(missing)).storeSlice(tail).toSlice();
}

// Up to four dots fit the minimum logical budget (4 + 4 per stroke).
// When the entire work bound is proved independently we can also omit
// points unreachable even by the largest vector allowed by the widths.
// Pack their coordinates behind a sentinel bit. Zero selects the general
// index. Only read short tails here; the full scan still checks every row.
// Also prove whether every row starts strictly to the right of x=0.
// A partial lookahead cannot establish this property.
fun inspectRows(tail: slice, maxX: int, maxY: int): (int,bool,int) {
    var right = true;
    var (x, y, fx, fl) = (0, 0, 0, 0);
    var leaf: uint16 = 0;
    var points = 1;
    // The same 249 bits can instead hold eight small (15+16 bit) dots.
    // This mode still charges actual direction work, unlike four probes.
    var packed = 1;
    var count = 0;
    var started = false;
    repeat (16) {
        val len = span(mutate tail, mutate leaf, [], mutate x, mutate y, mutate fx, mutate fl, started);
        started = true;
        right = right && x>0;
        if (len == 0) {
            count += 1;
            if (count > 8 || x >= 32768 || y >= 65536) { packed = 0; }
            if (packed != 0) { packed = (packed<<31)|(x<<16)|y; }
            if (points != 0 && x <= maxX && y <= maxY) {
                points = points >= (1<<248) ? 0 : (points<<62)|(x<<31)|y;
            }
        }
        x += len;
        if (tail.isEmpty()) {
            if (points == 0 && right && packed != 0) { return (packed,right,count); }
            return (points,right,0);
        }
    }
    return (0,false,0);
}

fun checkDots(points: int, x: int, y: int, dx: int, dy: int) {
    var pending = points;
    while (pending > 1) {
        val u = ((pending>>31)&MAX_COORD)-x;
        val v = (pending&MAX_COORD)-y;
        assert (u < 0 || u > dx || v < min(0, dy) || v > max(0, dy) ||
                u*dy != v*dx) throw BAD_VMA;
        pending >>= 62;
    }
}

fun startCanvasScan(payload: cell, size: int, leaves: map<uint16, cell>, total: int): (CanvasScan,int) {
    var s = payload.beginParse();
    assert (s.remainingBitsCount() >= 32) throw BAD_VMA;
    assert (s.loadUint(32) == 0x564d4101) throw BAD_VMA;
    var flags = 0;
    var remaining = 0;
    var widths = 0;
    if (s.remainingBitsCount() >= 8 && s.preloadUint(8) == 254) {
        s.skipBits(8);
        // The prefix always fits in the first full cell of a multi-cell stream.
        var leaf: uint16 = 0;
        val code = nextVarint(mutate s, mutate leaf, []);
        remaining = (code>>4)+1;
        flags = (code&15)|HAS_VECTORS;
        assert (remaining <= CANVAS_STROKES) throw BAD_VMA;
        if ((flags&SHORT) != 0) {
            widths = (4<<16)|(5<<11)|(2<<6)|5;
        } else {
            assert (s.remainingBitsCount() >= 24) throw BAD_VMA;
            widths = s.loadUint(24);
            assert (widths>0 && widths<(1<<21) && (widths&63) <= 32) throw BAD_VMA;
        }
    }
    val stride = (widths>>16)+((widths>>11)&31)+((widths>>6)&31)+(widths&63);
    assert (remaining*stride <= (size-4)*8) throw BAD_VMA;
    var points = 0;
    var columnDots = 0;
    var afterColumn = false;
    var rowBytes = 0;
    if ((flags&DOTS) != 0) {
        val header = payload.beginParse().remainingBitsCount()-s.remainingBitsCount();
        val suffix = size*8-header-((remaining*stride+7)/8)*8;
        assert (suffix > 0) throw BAD_VMA;
        rowBytes = suffix/8;
        if (suffix <= 512) {
            val a = widths>>16;
            val b = (widths>>11)&31;
            val c = (widths>>6)&31;
            val d = widths&63;
            val axes = (flags&AXES) != 0;
            // Each distinct direction requires a distinct displacement.
            // A successful lookahead reads at most 16 one-byte-or-longer records.
            val bounded = axes || (min(16,rowBytes)<<(c+d)) <= 4*remaining;
            val maxX = bounded ? remaining*((1<<a)-1)+(axes ? (1<<d) : (1<<c)-1) : MAX_COORD;
            val maxY = bounded ? ((1<<b)-1)+(1<<d) : MAX_COORD;
            val (dots,right,count) = inspectRows(rowSuffix(leaves, total, suffix), maxX, maxY);
            afterColumn = right && a == 0;
            columnDots = afterColumn ? count : 0;
            points = count == 0 || afterColumn ? dots : 0;
        }
    }
    val scan = CanvasScan {points, columnDots, afterColumn, dotBudget: 4, cursor: beginCell().storeSlice(s).endCell(), ends: [], extra: [],
        known: [], x: 0, y: 0, count: 0, workLeft: MAX_WORK, leaf: 0, touchesX: false, touchesY: false,
        flags, remain: remaining, widths, used: 0, prev: -1, separated: true, allAxes: true, seenDot: false,
        firstX: 0, firstLen: 0, started: false, dotPending: false, dotAfter: 0};
    return (scan,scan.indexCells(rowBytes));
}

// Bound future checkpoint dictionaries before processing the first vector.
// Each Patricia map with n inline entries uses at most 2n cells. Follow
// the scanner's actual branches even for flags that are later rejected.
fun CanvasScan.indexCells(self, rowBytes:int):int {
    val vectors = self.remain as int;
    if (vectors == 0) { return 0; }
    val a = self.widths>>16;
    val b = (self.widths>>11)&31;
    val c = (self.widths>>6)&31;
    val d = self.widths&63;
    val axes = (self.flags&AXES) != 0;
    val choices = axes ? 3 : 1<<(c+d);
    if (self.columnDots != 0) {
        return 2*(min(vectors,choices)+1+rowBytes);
    }
    if ((self.flags&DOTS) == 0 || self.points != 0) {
        if ((self.flags&SEPARATE) != 0) { return 0; }
        if (c == 0) { return 2; }
        if (b == 0 || a == 0) { return 2*(1+min(vectors,choices)); }
        return 2*min(vectors,choices<<periodBits(axes,b,c,d));
    }
    if (axes) { return 2*vectors; }
    // One interval per vector, eight directions per page. Positions
    // include rows too; each row needs at least one byte.
    val starts = self.afterColumn ? 1 : vectors;
    return 2*(vectors + (vectors+7)/8 + min(CANVAS_STROKES,starts+rowBytes));
}

// For nonvertical parallel lines only overlapping X ranges matter.
// While an earlier interval can still touch us, |delta X| <= max dx.
// Thus |dx*delta Y - dy*delta X| is strictly below this power of two
// (axis directions are normalized to unit steps). Equal low bits then
// imply equal lines. Once expired, a slot can be reused safely.
fun periodBits(axes: bool, b: int, c: int, d: int): int {
    return axes ? 1+max(b,d) : 1+c+max(b,d);
}

@inline
fun checkColumn(mutate slopes: map<uint64, bool>, mutate ends: map<uint158, uint31>,
                prev: int, y: int, dx: int, dy: int, v: int) {
    // All starts are on x=0. A nonvertical supporting line
    // intersects that column at exactly one y. Only equal starts
    // can collide, and the sorted stream groups them together.
    if (dx == 0) {
        val prior = ends.setAndGetPrevious(0, v);
        assert (!prior.isFound || prior.loadValue()<y) throw BAD_VMA;
        slopes = [];
    } else if (prev < 0 || ((prev>>63)&MAX_COORD) != y) {
        slopes = [];
    } else {
        val priorDx = (prev>>32)&MAX_COORD;
        if (priorDx != 0) {
            if (slopes.isEmpty()) {
                slopes.set(slope(priorDx, (prev&0xffffffff)-MAX_COORD) as uint64, true);
            }
            assert (slopes.addIfNotExists(slope(dx, dy) as uint64, true)) throw BAD_VMA;
        }
    }
}

@inline
fun recordDirection(ends: map<uint158, uint31>, mutate extra: map<uint16, slice>,
                    mutate page: builder, mutate pageNo: int, x: int, y: int, dir: uint63) {
    // Line keys begin with the direction. Check this prefix
    // before insertion rather than storing a second set.
    val last = ends.findKeyLessOrEqual((dir<<95)|((1<<95)-1));
    if (!last.isFound || (last.getKey()>>95) != dir) {
        page = page.storeUint((x<<94)|(y<<63)|dir, 125);
        if (page.bitsCount() == 1000) {
            extra.set(pageNo, page.toSlice());
            pageNo += 1;
            page = beginCell();
        }
    }
}

// SEPARATE avoids building a line index when there are no dots. Verify
// the claim pairwise, including collinearity at touching X endpoints.
// OR the packed fields across checkpoints to prove minimal widths.
fun CanvasScan.vectors(mutate self, mutate s: slice, leaves: map<uint16, cell>, mutate fold: builder): bool {
    val w = self.widths;
    val a = w>>16;
    val b = (w>>11)&31;
    val c = (w>>6)&31;
    val d = w&63;
    val sum = a+b+c+d;
    val axes = (self.flags&AXES) != 0;
    val points = self.points;
    val indexDots = (self.flags&DOTS) != 0 && points == 0;
    val separate = (self.flags&SEPARATE) != 0;
    val columnDots = self.columnDots;
    var workLeft = self.workLeft;
    val column = !indexDots && a == 0;
    val baseline = !indexDots && b == 0;
    val mask = (1<<periodBits(axes,b,c,d))-1;
    val afterColumn = self.afterColumn;
    val indexed = !separate || indexDots;
    val checkLines = indexed || points != 0;
    var known = self.known;
    var dotBudget = self.dotBudget;
    var (px, remaining, leaf, prev, separated, allAxes, ends, extra, used, touchX, touchY) = (self.x,
        self.remain, self.leaf, self.prev, self.separated, self.allAxes, self.ends, self.extra, self.used,
        self.touchesX, self.touchesY);
    // First occurrences arrive in paint order. Append eight 125-bit
    // (start, direction) pairs per leaf instead of indexing each pair.
    var page = beginCell();
    var pageNo = 0;
    if (!extra.isEmpty()) {
        // Reopen the last partial page across checkpoints. This makes the
        // direction bound independent of where the gas cutoff falls.
        val last = extra.findLast();
        pageNo = last.getKey();
        val tail = last.loadValue();
        if (tail.remainingBitsCount() == 1000) { pageNo += 1; }
        else { page = page.storeSlice(tail); }
    }
    while (remaining>0 && getGasConsumedAtTheMoment()<760000) {
        var raw = s.remainingBitsCount()>=sum ? s.loadUint(sum) : part(mutate s, mutate leaf, leaves, sum);
        used |= raw;
        val rv = raw&((1<<d)-1);
        raw >>= d;
        val ru = raw&((1<<c)-1);
        raw >>= c;
        val y = raw&((1<<b)-1);
        val step = raw>>b;
        val n = rv+1;
        val dx = axes ? (ru == 0 ? 0 : n) : ru;
        val dy = axes ? (ru == 2 ? -n : n) : zigzag(n);
        val x = px+step;
        val end = x+dx;
        val v = y+dy;
        assert (((end|v)>>31)==0) throw BAD_VMA;
        if (axes) {
            assert (ru<3) throw BAD_VMA;
        } else {
            assert (dx != 0 || dy>0) throw BAD_VMA;
            allAxes = allAxes && (dx == 0 || dx == dy || dx == -dy);
        }
        val order = (x<<94)|(y<<63)|(dx<<32)|(dy+MAX_COORD);
        if (step == 0 && prev >= 0) {
            assert (!separate) throw BAD_VMA;
            separated = false;
        } else if (prev >= 0) {
            val oldDx = (prev>>32)&MAX_COORD;
            if (step<oldDx) {
                separated = false;
            } else if (step == oldDx && separate) {
                val oldDy = (prev&0xffffffff)-MAX_COORD;
                val oldY = (prev>>63)&MAX_COORD;
                assert (y != oldY+oldDy || oldDx*dy != oldDy*dx) throw BAD_VMA;
            }
        }
        assert (order>prev) throw BAD_VMA;
        px = x;
        touchX = touchX | (x==0);
        touchY = touchY | (y==0) | (v==0);
        if (checkLines) {
            if (columnDots != 0) {
                // All vector starts precede all rows in paint order. Each
                // distinct off-axis direction is charged once for every dot.
                var q = points;
                while (q > 1) {
                    val u = (q>>16)&32767;
                    val delta = (q&65535)-y;
                    assert (u > dx || delta < min(0,dy) || delta > max(0,dy) || u*dy != delta*dx) throw BAD_VMA;
                    q >>= 31;
                }
                val dir = slope(dx,dy);
                val prior = ends.setAndGetPrevious(dir as uint158, dx == 0 ? v : y);
                if (prior.isFound) { assert (prior.loadValue() < y) throw BAD_VMA; }
                else if (dir != VERTICAL && dir != RISING && dir != FALLING) {
                    assert (workLeft >= columnDots) throw BAD_VMA;
                    workLeft -= columnDots;
                }
                dotBudget += stepCost(prev < 0 ? 0 : prev>>63,y)+bytesFor(dx)+bytesFor(dy);
                if (remaining == 1) { known.set(y,true); }
            } else if (points > 1) {
                checkDots(points, x, y, dx, dy);
            }
            if (indexed && columnDots == 0) {
                if (column) {
                    checkColumn(mutate known, mutate ends, prev, y, dx, dy, v);
                } else if (baseline) {
                    // A nonhorizontal line intersects y=0 only once.
                    if (step != 0) { known = []; }
                    else if (prev >= 0) {
                        if (known.isEmpty()) {
                            known.set(slope((prev>>32)&MAX_COORD,(prev&0xffffffff)-MAX_COORD) as uint64,true);
                        }
                        assert (known.addIfNotExists(slope(dx,dy) as uint64,true)) throw BAD_VMA;
                    }
                } else if (c == 0 && !indexDots) {
                    val prior = ends.setAndGetPrevious(0,v);
                    assert (step > 0 || !prior.isFound || prior.loadValue() < y) throw BAD_VMA;
                } else {
                    val dir = slope(dx, dy);
                    val t = dir == VERTICAL ? y : x;
                    val key = lineKey(x, y, dir);
                    val stop = dir == VERTICAL ? v : end;
                    if (!indexDots) {
                        // Vertical intervals can only collide within one X group.
                        if (step != 0) { ends.delete(0); }
                        val slot = dir == VERTICAL ? 0 : (dir<<64)|(key&mask);
                        val prior = ends.setAndGetPrevious(slot as uint158, stop);
                        assert (!prior.isFound || prior.loadValue()<t) throw BAD_VMA;
                    } else {
                        val pos = (key<<31)|t;
                        if (!separate) {
                            val prior = ends.findKeyLessOrEqual(pos);
                            assert (!prior.isFound || (prior.getKey()>>31) != key || prior.loadValue()<t) throw BAD_VMA;
                        }
                        if (dir != VERTICAL && dir != RISING && dir != FALLING) {
                            recordDirection(ends, mutate extra, mutate page, mutate pageNo, x, y, dir);
                        }
                        ends.set(pos, stop);
                        if (!axes) {
                            // Vectors are already ordered. Only later row insertions
                            // need to look up both neighbours of a position.
                            val p = (x<<31)|y;
                            val before = prev < 0 ? 0 : prev>>63;
                            dotBudget += stepCost(before, p)+bytesFor(dx)+bytesFor(dy);
                            // With every vector at x=0 and every row at x>0,
                            // only the final vector can neighbour a row insertion.
                            if (afterColumn ? remaining == 1 : (prev < 0 || before != p)) {
                                known.set(p, true);
                            }
                        }
                    }
                }
            }
        }
        emit(mutate fold,x,y,end,v);
        prev = order;
        remaining -= 1;
    }
    self.workLeft = workLeft;
    self.count += self.remain-remaining;
    self.remain = remaining;
    self.leaf = leaf;
    self.dotBudget = dotBudget;
    self.known = known;
    self.ends = ends;
    if (page.bitsCount() != 0) { extra.set(pageNo, page.toSlice()); }
    self.extra = extra;
    self.touchesX = touchX;
    self.touchesY = touchY;
    if (remaining>0) {
        self.x = px;
        self.prev = prev;
        self.separated = separated;
        self.allAxes = allAxes;
        self.used = used;
        return false;
    }
    assert (allAxes == axes && separate == separated) throw BAD_VMA;
    val wd = bits(used&((1<<d)-1));
    used >>= d;
    val wc = bits(used&((1<<c)-1));
    used >>= c;
    val wb = bits(used&((1<<b)-1));
    val wa = bits(used>>b);
    val tiny = self.count <= 3 && axes && wa <= 4 && wb <= 5 && wd <= 5;
    assert (tiny == ((self.flags&SHORT) != 0) && (tiny || (wa == a && wb == b && wc == c && wd == d))) throw BAD_VMA;
    val padding = s.remainingBitsCount()&7;
    if (padding != 0) {
        assert (s.loadUint(padding) == 0) throw BAD_VMA;
    }
    // Do not carry line or column overlap state through later row
    // checkpoints when dot coverage is absent or already proved.
    if (!indexDots) {
        self.ends = [];
        if (columnDots == 0) { self.known = []; }
    }
    // Once vectors finish these two vector-only checkpoint fields are free.
    // Sorted starts plus the validated width bound every endpoint's x.
    // To the right of that bound every first direction has already occurred.
    self.prev = px + (axes ? (1<<d) : ((1<<c)-1));
    self.used = pageNo*8 + page.bitsCount()/125;
    self.x = 0;
    return true;
}

// Strictly increasing starts, disjoint open x intervals. The only possible
// collinear contact is at the previous endpoint, with the same direction.
fun CanvasScan.axisRun(mutate self, mutate s:slice, leaves:map<uint16,cell>, mutate fold:builder):bool {
    val w = self.widths;
    val a = w>>16;
    val b = (w>>11)&31;
    val c = (w>>6)&31;
    val d = w&63;
    val sum = a+b+c+d;
    val lenMask = (1<<d)-1;
    val dirMask = (1<<c)-1;
    val yMask = (1<<b)-1;
    var (px,remaining,leaf,prev,used,touchX,touchY) =
        (self.x,self.remain,self.leaf,self.prev,self.used,self.touchesX,self.touchesY);
    // With no dx field all directions are vertical. Strict x growth
    // excludes overlaps. Decode runs within a cell in bounded groups.
    if (c==0) {
        while (remaining>0 && getGasConsumedAtTheMoment()<760000) {
            var batch = min(8, min(remaining,s.remainingBitsCount()/sum));
            if (batch==0) { batch=1; }
            repeat (batch) {
                val raw = s.remainingBitsCount() >= sum ? s.loadUint(sum) : part(mutate s,mutate leaf,leaves,sum);
                used |= raw;
                val y = (raw>>d)&yMask;
                val v = y+(raw&lenMask)+1;
                val step = raw>>(b+d);
                assert (step>0 || prev<0) throw BAD_VMA;
                px += step;
                assert (px<=MAX_COORD && v<=MAX_COORD) throw BAD_VMA;
                touchX = touchX || px==0;
                touchY = touchY || y==0;
                emit(mutate fold,px,y,px,v);
                prev=0;
            }
            remaining -= batch;
        }
    }
    while (remaining>0 && getGasConsumedAtTheMoment()<760000) {
        var raw = s.remainingBitsCount() >= sum ? s.loadUint(sum) : part(mutate s,mutate leaf,leaves,sum);
        used |= raw;
        val n = (raw & lenMask)+1;
        raw >>= d;
        val dir = raw & dirMask;
        assert (dir<3) throw BAD_VMA;
        raw >>= c;
        val y = raw & yMask;
        val step = raw>>b;
        val x = px+step;
        val end = dir == 0 ? x : x+n;
        val v = dir == 2 ? y-n : y+n;
        assert (((end|v)>>31)==0) throw BAD_VMA;
        if (prev >= 0) {
            assert (step > 0 && x >= (prev>>33)) throw BAD_VMA;
            assert (prev != ((x<<33)|(y<<2)|dir)) throw BAD_VMA;
        }
        prev = (end<<33)|(v<<2)|dir;
        px = x;
        touchX = touchX | (x==0);
        touchY = touchY | (y==0) | (v==0);
        emit(mutate fold,x,y,end,v);
        remaining -= 1;
    }
    self.count += self.remain-remaining;
    self.remain = remaining;
    self.leaf = leaf;
    self.touchesX = touchX;
    self.touchesY = touchY;
    if (remaining>0) {
        self.x = px;
        self.prev = prev;
        self.used = used;
        return false;
    }
    val wd = bits(used&lenMask);
    used >>= d;
    val wc = bits(used&dirMask);
    used >>= c;
    val wb = bits(used&yMask);
    val wa = bits(used>>b);
    val tiny = self.count <= 3 && wa <= 4 && wb <= 5 && wd <= 5;
    assert (tiny == ((self.flags&SHORT) != 0) && (tiny || (wa == a && wb == b && wc == c && wd == d))) throw BAD_VMA;
    val padding = s.remainingBitsCount()&7;
    if (padding != 0) { assert (s.loadUint(padding) == 0) throw BAD_VMA; }
    self.x = 0;
    return true;
}

// No vectors, or vector prefix explicitly forbids dots. No spatial
// index can be needed, provided a zero length is rejected in the latter.
fun CanvasScan.simpleRows(mutate self,mutate s:slice, leaves:map<uint16,cell>, total:int,mutate fold:builder):bool {
    var (x,y,count,leaf,tx,ty,firstX,firstLen,started) = (self.x as int,self.y as int,self.count,self.leaf,
        self.touchesX,self.touchesY,self.firstX as int,self.firstLen as int,self.started);
    val vectors = self.flags != 0;
    while (getGasConsumedAtTheMoment()<760000) {
        if (s.isEndOfBits()) {
            if (s.remainingRefsCount()!=0) { s = s.loadRef().beginParse(); }
            else {
                if (leaf+1 == total) { break; }
                leaf += 1;
                s = leaves.mustGet(leaf,BAD_VMA).beginParse();
            }
        }
        count += 1;
        assert (count <= CANVAS_STROKES) throw BAD_VMA;
        val len = span(mutate s,mutate leaf,leaves,mutate x,mutate y,mutate firstX,mutate firstLen,started);
        assert (!vectors || len!=0) throw BAD_VMA;
        started = true;
        tx = tx | (x==0);
        ty = ty | (y==0);
        appendStroke(mutate fold,x,y,x+len,y);
        x += len;
    }
    if (s.isEmpty() && leaf+1==total) {
        assert (tx && ty) throw BAD_VMA;
        return true;
    }
    self.cursor = beginCell().storeSlice(s).endCell();
    self.x=x;
    self.y=y;
    self.count=count;
    self.leaf=leaf;
    self.touchesX=tx;
    self.touchesY=ty;
    self.firstX=firstX;
    self.firstLen=firstLen;
    self.started=started;
    return false;
}

fun CanvasScan.advance(mutate self, leaves: map<uint16, cell>, total: int, mutate fold: builder): bool {
    var s = self.cursor.beginParse();
    if (self.remain>0) {
        val simple = (self.flags & (AXES|SEPARATE|DOTS)) == (AXES|SEPARATE);
        val done = simple ? self.axisRun(mutate s,leaves,mutate fold) : self.vectors(mutate s,leaves,mutate fold);
        if (!done) {
        self.cursor = beginCell().storeSlice(s).endCell();
        return false;
        }
    }
    if ((self.flags&DOTS)==0) { return self.simpleRows(mutate s,leaves,total,mutate fold); }
    var known = self.known;
    var dotBudget = self.dotBudget;
    val ends = self.ends;
    val extra = self.extra;
    val charge = !extra.isEmpty() || self.columnDots != 0;
    var (x, y, count, leaf, touchesX, touchesY, firstX, firstLen, started, dotPending, dotAfter,
        workLeft, seenDot) = (self.x as int, self.y as int, self.count, self.leaf,
        self.touchesX, self.touchesY, self.firstX as int, self.firstLen as int,
        self.started, self.dotPending, self.dotAfter, self.workLeft, self.seenDot);
    while (getGasConsumedAtTheMoment()<760000) {
        // Charge only directions first encountered at or before this dot
        // in canonical paint order. A single dot can span many checkpoints.
        if (dotPending) {
            val entry = extra.get(dotAfter);
            if (!entry.isFound) {
                dotPending = false;
            } else {
                var page = entry.loadValue();
                dotAfter += 1;
                while (!page.isEmpty()) {
                    val first = page.loadUint(62);
                    val dir = page.loadUint(63);
                    if (first > ((x<<31)|y)) {
                        dotPending = false;
                        break;
                    }
                    assert (workLeft>0) throw BAD_VMA;
                    workLeft -= 1;
                    // For a common x=0 origin a primitive direction can meet
                    // a lattice dot only at a multiple of its horizontal step.
                    if (self.afterColumn) {
                        val dx = dir>>32;
                        if (x%dx==0) {
                            val k = lineKey(x,y,dir);
                            val hit = ends.get((k<<31) as uint158);
                            assert (!hit.isFound || hit.loadValue()<x) throw BAD_VMA;
                        }
                    } else { assert (!covers(ends, x, y, dir)) throw BAD_VMA; }
                }
            }
            continue;
        }
        if (s.isEndOfBits()) {
            if (s.remainingRefsCount() != 0) {
                s = s.loadRef().beginParse();
            } else {
                if (leaf+1 == total) { break; }
                leaf += 1;
                s = leaves.mustGet(leaf, BAD_VMA).beginParse();
            }
        }
        count += 1;
        assert (count <= CANVAS_STROKES) throw BAD_VMA;
        val len = span(mutate s, mutate leaf, leaves, mutate x, mutate y,
            mutate firstX, mutate firstLen, started);
        started = true;
        touchesX = touchesX || x == 0;
        touchesY = touchesY || y == 0;

        if (len == 0 && self.flags != 0) {
            assert ((self.flags&DOTS) != 0) throw BAD_VMA;
            seenDot = true;
            if (x > self.prev) {
                assert (workLeft>=self.used) throw BAD_VMA;
                workLeft -= self.used;
            } else {
            if (self.points == 0) {
                assert (!covers(ends, x, y, VERTICAL) && !covers(ends, x, y, RISING) &&
                        !covers(ends, x, y, FALLING)) throw BAD_VMA;
            }
            dotPending = !extra.isEmpty();
            dotAfter = 0;
            }
        }
        if (charge) {
            dotBudget += addCost(mutate known, x, y, len, 0);
        }
        // A dot may need more checkpoints for coverage. Emit it only here.
        emit(mutate fold,x,y,x+len,y);
        x += len;
    }
    if (s.isEmpty() && leaf+1 == total && !dotPending) {
        assert (touchesX && touchesY && seenDot == ((self.flags&DOTS) != 0) && MAX_WORK-workLeft <= dotBudget) throw BAD_VMA;
        return true;
    }
    self.cursor = beginCell().storeSlice(s).endCell();
    self.dotBudget = dotBudget;
    self.known = known;
    self.x = x;
    self.y = y;
    self.count = count;
    self.leaf = leaf;
    self.touchesX = touchesX;
    self.touchesY = touchesY;
    self.firstX = firstX;
    self.firstLen = firstLen;
    self.started = started;
    self.dotPending = dotPending;
    self.dotAfter = dotAfter;
    self.workLeft = workLeft;
    self.seenDot = seenDot;
    return false;
}
