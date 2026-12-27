package main

import (
	"bufio"
	"encoding/csv"
	"fmt"
	"net/http"
	"os"
	"strconv"
	"strings"
	"time"
)

var counters = []string{
	"monoize_payload_spills_total", "monoize_image_decodes_total", "monoize_payload_disk_bytes", "monoize_payload_disk_peak_bytes",
	"monoize_payload_spool_written_bytes_total", "monoize_responses_ws_handshake_total", "monoize_responses_ws_create_total",
	"monoize_memory_rejections_total", "monoize_responses_prefix_budget_miss_total",
}

var timers = []string{"image_permit_wait", "image_memory_wait", "image_blocking_queue", "image_codec", "post_receive_prep", "responses_ws_send", "responses_ws_handshake", "responses_prefix", "responses_ws_first_frame", "runtime_schedule_lag", "image_cache_write", "health_lock", "affinity_lock"}

func metrics(client *http.Client) map[string]float64 {
	g := map[string]float64{}
	req, _ := http.NewRequest("GET", "http://127.0.0.1:8181/metrics", nil)
	req.Header.Set("Authorization", auth(0))
	r, e := client.Do(req)
	if e != nil {
		return g
	}
	defer r.Body.Close()
	if r.StatusCode != 200 {
		return g
	}
	scan := bufio.NewScanner(r.Body)
	for scan.Scan() {
		s := scan.Text()
		if !strings.HasPrefix(s, "monoize_") {
			continue
		}
		col := strings.Fields(s)
		if len(col) < 2 {
			continue
		}
		val, err := strconv.ParseFloat(col[1], 64)
		if err != nil {
			continue
		}
		name, _, _ := strings.Cut(col[0], "{")
		switch name {
		case "monoize_image_cache_total":
			label := strings.Split(col[0], "\"")
			if len(label) >= 3 {
				g["image_"+label[1]] += val
			}
		case "monoize_prefix_cache_total":
			// {cache="http",result="hit"}
			label := strings.Split(col[0], "\"")
			if len(label) >= 5 {
				g[label[1]+"_"+label[3]] += val
			}
		case "monoize_memory_bytes", "monoize_payload_disk_written_bytes_total":
			label := strings.Split(col[0], "\"")
			if len(label) >= 3 {
				g[label[1]] += val
			}
		default:
			g[name] += val
		}
	}
	return g
}

func fields(path string, values map[string]float64) {
	b, err := os.ReadFile(path)
	if err != nil {
		return
	}
	for _, l := range strings.Split(string(b), "\n") {
		cols := strings.Fields(l)
		if len(cols) < 2 {
			continue
		}
		n, err := strconv.ParseFloat(cols[1], 64)
		if err == nil {
			values[strings.TrimSuffix(cols[0], ":")] = n
		}
	}
}

func monitor() {
	started := time.Now()
	client := &http.Client{Timeout: 500 * time.Millisecond}
	out := csv.NewWriter(os.Stdout)
	header := strings.Fields("ms rss cgroup estimated cache work spool pressure spills decodes limit target cpuus io metrics_ok cgroup_working direct overflow migration disk_live disk_peak spool_written handshakes creates rejected prefix_misses periods throttled throttle_us anon file inactive_file sock kernel image_inline image_disk image_unchanged image_miss prefix_bytes snapshot_bytes index_rejections pool_bytes pool_entries pool_evictions http_hit http_miss upstream_hit upstream_miss")
	for _, t := range timers {
		header = append(header, t+"_s", t+"_n")
	}
	out.Write(header)
	for {
		v := map[string]float64{}
		for _, f := range []string{"/sys/fs/cgroup/cpu.stat", "/sys/fs/cgroup/memory.stat", "/proc/1/status", "/proc/1/io"} {
			fields(f, v)
		}
		now := time.Since(started).Milliseconds()
		usage, _ := os.ReadFile("/sys/fs/cgroup/memory.current")
		g := metrics(client)
		ok := 0.
		if g["limit"] > 0 {
			ok = 1
		}
		row := []float64{float64(now), v["VmRSS"] * 1024, float64(atoi(string(usage))), g["estimated"], g["cache"], g["work"], g["spool"], g["monoize_memory_pressure"], g[counters[0]], g[counters[1]], g["limit"], g["target"], v["usage_usec"], v["write_bytes"], ok, g["cgroup_working"], g["direct"], g["overflow"], g["migration"]}
		for _, key := range counters[2:] {
			row = append(row, g[key])
		}
		row = append(row, v["nr_periods"], v["nr_throttled"], v["throttled_usec"], v["anon"], v["file"], v["inactive_file"], v["sock"], v["kernel"], g["image_inline"], g["image_disk"], g["image_unchanged"], g["image_miss"], g["monoize_responses_prefix_bytes"], g["monoize_responses_snapshot_bytes"], g["monoize_responses_index_rejections_total"], g["prefixes"], g["monoize_prefix_cache_entries"], g["monoize_prefix_cache_evictions_total"], g["http_hit"], g["http_miss"], g["upstream_hit"], g["upstream_miss"])
		for _, t := range timers {
			n := "monoize_" + t + "_seconds"
			row = append(row, g[n+"_sum"], g[n+"_count"])
		}
		if len(row) != len(header) {
			panic(fmt.Sprint(len(row), len(header)))
		}
		data := make([]string, len(row))
		for i, v := range row {
			data[i] = strconv.FormatFloat(v, 'f', -1, 64)
		}
		out.Write(data)
		out.Flush()
		if out.Error() != nil {
			return
		}
		time.Sleep(300 * time.Millisecond)
	}
}
