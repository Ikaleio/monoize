package main

import (
	"encoding/json"
	"fmt"
	"github.com/gorilla/websocket"
	"net/http"
	"os"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

var active, peak atomic.Int64
var builders = make(chan struct{}, 8)
var lock sync.Mutex
var errs = map[string]int{}
var times = map[string][]int{}
var sent, done, skipped, followups, wireBytes, planned atomic.Int64
var rows []Obj
var lens = map[string][]int{}
var direct bool

func record(key string, n int) { lock.Lock(); times[key] = append(times[key], n); lock.Unlock() }
func fail(k string, e error) {
	lock.Lock()
	defer lock.Unlock()
	errs[k]++
	if errs[k] <= 1 {
		fmt.Fprintln(os.Stderr, k, fmt.Sprintf("%T", e))
	}
}
func stats(reset bool) Obj {
	method := "GET"
	if reset {
		method = "POST"
	}
	r, _ := http.NewRequest(method, "http://127.0.0.1:8182/stats", nil)
	res, e := http.DefaultClient.Do(r)
	if e != nil {
		panic(e)
	}
	defer res.Body.Close()
	var d Obj
	json.NewDecoder(res.Body).Decode(&d)
	return d
}

var epoch = time.Now().UnixMilli()

func outcome(e error) string {
	if e == nil {
		return ""
	}
	if strings.Contains(e.Error(), "timeout") || strings.Contains(e.Error(), "deadline exceeded") {
		return "timeout"
	}
	for _, p := range []string{"gateway ", "http", "handshake"} {
		if strings.HasPrefix(e.Error(), p) {
			return e.Error()
		}
	}
	return "turn"
}

func send(i int, mode string, c *websocket.Conn, h *hub, parts [][]byte, t time.Time) received {
	n := active.Add(1)
	defer active.Add(-1)
	for old := peak.Load(); old < n; old = peak.Load() {
		if peak.CompareAndSwap(old, n) {
			break
		}
	}
	sent.Add(1)
	switch mode {
	case "http":
		return post(i, parts)
	case "mux":
		return h.send(i, parts, t)
	default:
		return exchange(c, parts, t)
	}
}

// "burst" keeps the first schedule. It lines up lanes of one rate in blocks, and the three rates then
// meet at up to three times the average load. In lane order, each rate is spread evenly.
var arrivals = os.Getenv("REPLAY_ARRIVALS")

// Each lane is a sequential agent. Missed deadlines are counted, never fanned
// out into parallel requests that would invalidate its parent reference.
func lane(i, total int, start time.Time, duration time.Duration, stress bool) {
	seat := i
	if arrivals == "burst" {
		seat = (i * 7919) % total
	}
	if stress {
		i = 4999
	}
	k := workload(i)
	gap := time.Minute / time.Duration(6+(i*17)%3)
	if stress {
		gap = time.Minute / 8
	}
	if qpm := atoi(arg(5)); qpm > 0 {
		gap = time.Minute / time.Duration(qpm)
	}
	phase := gap * time.Duration(seat) / time.Duration(total)
	end := start.Add(duration)
	var c *websocket.Conn
	var prev string
	mode := inbound(i)
	var h *hub
	defer func() {
		if c != nil {
			c.Close()
		}
	}()
	for j, t := 0, start.Add(phase); t.Before(end); j, t = j+1, t.Add(gap) {
		if stress && j >= len(paths[i]) {
			break
		}
		planned.Add(1)
		if time.Since(t) > gap {
			// A later delta must never refer to the parent of a skipped turn.
			prev = ""
			skipped.Add(1)
			continue
		}
		time.Sleep(time.Until(t))
		var e error
		if mode == "mux" {
			h, e = getHub(i)
		} else if mode != "http" && c == nil {
			c, e = dial(i, i)
		}
		if e != nil {
			fail(outcome(e), e)
			prev = ""
			continue
		}
		if mode == "http" {
			prev = ""
		}
		if k == "Clean" {
			prev = ""
		}
		builders <- struct{}{}
		parts, delta, step := payload(i, j, total, k, prev)
		<-builders
		if delta {
			followups.Add(1)
		}
		sz := 0
		for _, p := range parts {
			sz += len(p)
		}
		before := time.Now()
		record("delay", int(before.Sub(t).Microseconds()))
		wireBytes.Add(int64(sz))
		result := send(i, mode, c, h, parts, before)
		failed := outcome(result.err)
		prev = result.id
		micros := 0
		if result.err != nil {
			fail(failed, result.err)
			if c != nil {
				c.Close()
				c = nil
			}
			prev = ""
		} else {
			micros = int(result.first - before.UnixMicro())
			phases(result.id, before.UnixMicro(), result.first)
			record(k, micros)
			record(mode, micros)
			record("ttfb", micros)
			record("e2e", int(time.Since(before).Microseconds()))
			done.Add(1)
		}
		lock.Lock()
		if !delta {
			lens[k] = append(lens[k], sz)
		}
		rows = append(rows, Obj{"in": mode, "lane": i, "turn": j, "ch": route(i, j, total), "kind": k, "session": step.S, "step": step.N, "tokens": step.Tokens, "nodes": step.Nodes, "images": len(step.Images), "bytes": sz, "delta": delta, "error": failed, "ttfb": micros, "scheduled": t.Sub(start).Microseconds(), "start": before.Sub(start).Microseconds(), "end": time.Since(start).Microseconds()})
		lock.Unlock()
	}
}
func load() {
	total, secs := atoi(arg(2)), atoi(arg(3))
	stress := arg(4) == "long"
	direct = arg(4) == "direct"
	prep()
	prewarm(total)
	warmHubs := connects.Load()
	warm := stats(true)
	st := time.Now().Add(time.Millisecond * 120)
	var wg sync.WaitGroup
	for i := 0; i < total; i++ {
		wg.Add(1)
		go func() { defer wg.Done(); lane(i, total, st, time.Duration(secs)*time.Second, stress) }()
	}
	wg.Wait()
	elapsed := time.Since(st).Seconds()
	out := Obj{"layout": layout, "warmHubs": warmHubs, "physicalHubs": connects.Load(), "plans": planned.Load(), "rows": rows, "warm": warm, "clients": total, "secs": secs, "elapsed": elapsed, "sent": sent.Load(), "ok": done.Load(), "missed": skipped.Load(), "errors": errs, "followups": followups.Load(), "wire": wireBytes.Load(), "peak": peak.Load(), "upstream": stats(false)}
	for k, v := range times {
		sort.Ints(v)
		out[k] = []int{len(v), pct(v, .5), pct(v, .9), pct(v, .99)}
	}
	for k, v := range lens {
		sort.Ints(v)
		out["bytes_"+k] = []int{len(v), pct(v, .5), pct(v, .9), pct(v, .99)}
	}
	fmt.Println(string(enc(out)))
}
func main() {
	switch arg(1) {
	case "mock":
		mock()
	case "run":
		load()
	case "monitor":
		monitor()
	case "ready":
		ready()
	}
}

// Check the actual listener from within the isolated network namespace.
func ready() {
	c := http.Client{Timeout: time.Second}
	for range 100 {
		r, e := c.Get("http://127.0.0.1:8181/health")
		if e == nil {
			r.Body.Close()
			if r.StatusCode == 200 {
				return
			}
		}
		time.Sleep(100 * time.Millisecond)
	}
	os.Exit(1)
}
