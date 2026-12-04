# Recordings for tests

| File | What |
|---|---|
| `lpd433.cu8` | 0.16 s of the air at 433.92 MHz: 2.4 MS/s, `cu8` (what `rtl_sdr` writes), RTL-SDR with the R820T tuner at 30 dB, antenna on, Haifa, 2026-11-12. Bytes 23 808 000 to 24 576 000 (from 4.96 s) of the 10 s `capture-433.cu8` kept on the device (`AGENTS.md`, "The user's device"). LPD433 traffic over a −71 dBFS floor: bursts 40–60 ms long and ~9 kHz wide on the 25 kHz grid (433.075 MHz + n × 25 kHz), the strongest at 434.225 MHz from 51 to 113 ms, and the receiver's own spike at the centre. |

| `tpms433.cu8` | 0.12 s of the air at 433.92 MHz, 2.4 MS/s, `cu8`, the same receiver at 30 dB, Haifa, 2026-12-04, recorded with `rtl_sdr` while the hub was at 480M: a Toyota tyre's pressure sensor passing by. Through the decoders' bridge `rtl_433` (25.02 and 25.12) reads one message at 0.030 s, 433.910 MHz: `Toyota d78481b0`, 32.5 psi, 19 °C. Bytes 107 548 800 to 108 124 800 (from 22.406 s) of `air-433-150s.cu8` on the device. |
| `ais162.cu8` | 0.25 s of the air at 162.000 MHz, 2.4 MS/s, `cu8`, the same receiver at 40 dB, Haifa, 2026-12-04, recorded with `rtl_sdr`: four ships' AIS messages. Through the decoders' bridge (narrowed to 96 kS/s, followed by 1.5 s of silence to fill AIS-catcher's block) AIS-catcher 0.70 reads 240544000, 428009088, 312678000 and 428043000, the last a static report naming `ILAN I`. Bytes 135 600 000 to 136 800 000 (from 28.25 s) of the 60 s `air-162-60s.cu8` on the device. |
| `fm101.cu8` | 0.1 s of the FM broadcast band at 101.0 MHz, 2.4 MS/s, `cu8`, the same receiver at 0.9 dB (at 15 a third of the samples were at full scale), Haifa, 2026-12-04, recorded with `rtl_sdr`: seven stations, 100.3, 100.5, 100.7, 101.0, 101.3, 101.5 and 101.8 MHz, which the RDS tour finds (`crates/sdr-decode/src/rds.rs`). Of the 20 s it is cut from, redsea read REKA at 100.3 and 101.3, MORESHET at 100.7, A-SHAMS (with its RadioText) at 101.0 and Haanhal at 101.5. Bytes 24 000 000 to 24 480 000 (from 5 s) of `fm-101-g1.cu8` on the device. |

The detector's regression test on it is in
`crates/sdr-viewer/src/pipeline.rs`: when the detector changes on purpose,
look at what it now finds (`cargo run --release -- testdata/lpd433.cu8
--snapshot 160x45`) before changing the numbers there.

Cut with:

```sh
dd if=capture-433.cu8 of=lpd433.cu8 bs=768000 skip=31 count=1
dd if=air-433-150s.cu8 of=tpms433.cu8 bs=4800 skip=22406 count=120
dd if=air-162-60s.cu8 of=ais162.cu8 bs=4800 skip=28250 count=250
dd if=fm-101-g1.cu8 of=fm101.cu8 bs=4800 skip=5000 count=100
```

The bridge's tests on `tpms433.cu8` and `ais162.cu8` need `rtl_433`
and AIS-catcher installed, on the `PATH`:
`cargo test -p sdr-decode -- --ignored live_`.
