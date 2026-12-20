# Measuring and correcting your speakers with REW

This guide shows two ways to tune the EQ of each output with REW (Room EQ Wizard, a free measurement program):

* **A – Automatic.** This program talks to REW directly. You click *Measure* and *Calculate*; REW does the
  sweep and the maths, and the filters go straight into the DSP.
* **B – Manual.** You do everything in REW yourself and paste REW's filter list into this program.

Both give the same kind of result. A is quicker; B works anywhere (no API needed) and lets you see every step.
Parts 1 and 2 are the same for both ways – do them first.

> **Easiest: the Calibrate room wizard.** Click *Calibrate room* in the top bar. It sets up the speakers (2.0, 2.1,
> 2.2, …), guides you through the mic and level, measures each speaker, calculates the EQ, matches levels, checks
> sub/main polarity and saves the result as a preset. This guide explains the same steps in detail and is still
> useful when something goes wrong.
>
> **Free REW or REW Pro?** REW's API can only *start* a sweep with a Pro licence. With free REW, use the wizard: it gets the outputs
> ready, you press *Measure → Start* in REW, and the new measurement is picked up automatically (the *Measure Out N*
> button in the REW window needs Pro). Everything else (reading, calculating filters) works in free REW.


---

## Part 1 – What you need and how to set it up

**Equipment**

* A measurement microphone with its **calibration file** (a USB measurement mic is simplest; an XLR mic needs an
  audio interface with phantom power).
* The computer running REW, with an audio output that feeds the DSP's input (or the source that feeds it).
* A mic stand. Hand-held measurements are not repeatable.

**REW, once**

1. *Preferences → Soundcard*: pick the output that feeds the DSP and the input the mic is on.
   For a USB mic, choose it as input. Use 48 kHz.
2. *Preferences → Cal files*: load the mic's calibration file. If there are two (0° and 90°), use 0° when the mic
   points at the speaker, 90° when it points at the ceiling.
3. Optional but useful: *Preferences → Soundcard → Calibrate soundcard* (a loopback cable from output to input)
   removes the interface's own response.

**This program, once**

* Set the **crossovers first** (Output → Frequency: the HP and LP pills). The EQ is tuned on top of them, and REW uses
  each output's passband as the range to correct.
* **Tweeters**: never play a sweep to a tweeter output whose high-pass is off. A full-range sweep can destroy it.
* Save a snapshot (preset menu → *Save snapshot*, e.g. "before tuning"). You can always go back to it.
* If two outputs are linked (a stereo pair), the EQ you apply to one is copied to the other. For left and right
  speakers in different spots of the room, unlink them first so each gets its own correction.

## Part 2 – Getting the level right (both ways)

1. Put the mic at the main listening position, at ear height, pointing as its calibration file says.
2. Turn the amplifier down. In REW, open *Measure* and set the sweep level to about **−20 dBFS**.
3. Press *Check levels* in REW's measure window. Turn the amplifier up slowly until REW reports a good level and the
   sound at the seat is clearly loud but comfortable (about **75–85 dB** at the seat). No distortion, no rattles.
4. Sweep settings that work well: *Start* 10 Hz, *End* 20 kHz (REW shows its own limits), *Length* 256k, one sweep.
5. Keep the room quiet: no fans, closed windows, nobody talking.

In this program the output meters show the level going to each amplifier channel. Nothing should reach the red
clip light during a sweep.

---

## Part 3A – The automatic way (REW's API)

**Switch the API on in REW:** *Preferences → API → Start server* (it listens on `127.0.0.1:4735`). You only need to
do this once per REW session.

Then in this program select an output and click **REW…** (below the EQ graph). On the *Automatic* tab:

1. The dot at the top turns **green** with REW's version and the number of measurements. If it stays red, see
   *Troubleshooting*.
2. **Measure.** Give the measurement a name (or keep the suggestion), leave both boxes ticked:
   * *Only this output plays* mutes the other outputs during the sweep,
   * *EQ off while measuring* bypasses this output's 7 EQ bands, so REW sees the speaker, not your old EQ.

   Click **Measure Out N**. REW plays its sweep (10–60 seconds); afterwards the mutes and bypasses are put back
   exactly as they were. The result appears on the EQ graph in grey.
3. **Calculate.** Check the *Range* (it starts as the output's crossover passband), *boost ≤* (6 dB is a good start;
   0–3 dB is safest) and *Q ≤* (10 by default; lower gives broader, gentler filters).
   Click **Calculate in REW and apply**. REW's own *Match target* works out up to 7 filters inside this unit's limits
   (flat target, −12…+12 dB), and they are loaded into the output right away. A snapshot named
   "before REW auto-EQ Out N" is saved first and *Undo* works too. The window shows the largest deviation before and
   the one predicted after.
4. **Check.** The white line on the graph is the response predicted with the EQ you now have. It moves when you drag a
   band, so you can fine-tune by hand. Then untick *EQ off while measuring* and measure again: the new grey curve is
   the real result.
5. Repeat for each output. Store the result in a preset slot of the unit (preset menu → *Store*) so the unit keeps it
   after power-off.

Other buttons:

* **Use REW's own filters** – if you matched or edited the filters yourself in REW's EQ window, this copies them in.
* **Show on graph** – draws any REW measurement on this output's graph (for a measurement made outside this program;
  it assumes the EQ was off when it was made).
* **Stop sweep** – appears while measuring; it stops REW's sweep.

While it works, this program changes a few REW settings for a moment – the measurement name, the *Configurable PEQ*
limits, the *match target* settings and REW's "blocking" mode – and sets them back when it is done.

AI agents can do the same through the API: `rew_status`, `rew_measure`, `rew_auto_eq`, `rew_apply_filters`.

## Part 3B – The manual way (paste)

1. **Prepare the output.** In this program select the output, click *Flatten all* (or set every band to *Bypass*) and
   mute the other outputs (or use *Solo*).
2. **Measure in REW.** *Measure* → choose the output channel that feeds the DSP → *Start*. Name the measurement after
   the output.
3. **Open REW's EQ window** (*EQ* button) with that measurement selected.
4. **Equaliser:** choose *Generic* → *Configurable PEQ*. In its settings set **7 filters**, gain **−12 to +12 dB**,
   Q from about **0.4 to 10**, frequency **20 Hz to 20 kHz**. This keeps REW inside what the unit can do.
5. **Target:** speaker type *None* (a flat line), then *Calculate target level*.
6. **Filter tasks:** set the *Match range* to the output's passband (e.g. 35–1600 Hz for a woofer crossed at 1.6 kHz),
   *Individual max boost* 3–6 dB, *Overall max boost* 0–3 dB, *Flatness target* 1 dB. Click **Match target**.
   REW fills in the filters and shows the predicted result.
7. **Export:** *File → Export → Filter settings as text* (choose the measurement). Open the file and copy its text.
8. **Paste:** in this program click **REW…** → *Manual* tab → paste → **Apply to Out N**. The window says how many
   filters it recognised. Peaks, low shelves and high shelves are taken; more than 7 filters are cut to 7.
9. Un-mute the other outputs, measure again and compare. *Undo* or your snapshot brings the old EQ back.

---

## Sub + kick bass (or any speakers that share the bass): measure first, then choose the crossover

With a sub-subwoofer and a separate kick bass, each should play its own band: the sub the deepest notes, the kick the
punch above it, the mains everything higher. The usual way to set this up:

1. **Measure each speaker on its own, with its crossover opened up.** Then you see how far each one really reaches in
   *this* room – where the sub starts to fade at the top, where the kick fades at the bottom, how low the mains go.
   Room position changes this a lot, so a number from the data sheet is only a starting point.
2. **Put each crossover where both neighbours are still strong** – ideally an octave or more where both play fully, with
   the crossover in the middle. If they hardly overlap, the crossover can only be a compromise; if there is a gap,
   there will be a dip there whatever you set (move the speakers, or accept it).
3. **Set the crossovers, then measure each speaker again** with its final filters and correct it with EQ.
4. **Match the levels**, then **check the polarity at each crossover**: mains + kick together, then kick + sub together,
   each as set and with the lower one's polarity flipped; keep whichever is louder around that crossover.
5. **Measure everything together** to check, and fine-tune by ear (a few ms of delay on the sub can tighten it more).

The *Calibrate room* wizard does exactly this: choose **2.1 + kick** in step 1 (Left/Right → Out 1/2, Kick → Out 3,
Sub → Out 4, both bass outputs fed with left + right), then in step 3 (*Crossover*) press **Measure open** for each
speaker and **Show and suggest**. It draws the measurements, shows where each one fades (the −6 dB points) and how much
they overlap, and puts the sliders on the suggested crossovers; adjust them if you like and **Apply**. While a speaker is measured open, a protective high-pass stays on (kick bass 30 Hz, mains
45 Hz, tweeters never below 800 Hz) – still keep the level moderate, and never open up a tweeter yourself.

## Good habits

* **Cut more than you boost.** Peaks are easy to remove. Dips caused by the room (reflections cancelling) do not fill
  up with boost – they only eat amplifier power and excursion.
* **Below about 300 Hz** the room dominates: correct carefully, with narrow filters if needed. **Above** that, use only
  broad, gentle filters; sharp corrections there usually sound worse.
* **Move the mic a little** (10–30 cm) and measure again. A dip that moves or vanishes is not worth correcting.
  In REW you can average several positions (*All SPL → Average the responses*) and match that instead.
* **Measure each way alone first** (woofer, tweeter), then everything together to check the crossover sum and the
  delay (the graph's *Sum* line predicts it).
* **Protect the speakers**: keep sweeps moderate, never remove a tweeter's high-pass, and keep the clip lights dark.

## Troubleshooting

| What you see | What to do |
|---|---|
| "REW is not reachable" | Start REW and its API server (*Preferences → API*). Check the address in the window (default `127.0.0.1:4735`). |
| The program runs on another computer (e.g. a small board next to the DSP) | REW's API normally only answers on its own computer. Run this program on the REW computer for the automatic way (`--link tcp:…` can reach a remote unit), or use the manual way. `--rew HOST:PORT` sets another address. |
| "REW did not make a new measurement" | Check REW's soundcard settings and levels (*Check levels* in REW). |
| "measured with the output's EQ on" | Measure again with *EQ off while measuring* ticked before *Calculate*. |
| REW found nothing to correct | The response is already within the flatness target in that range. |
| The result sounds thin or harsh | Lower *boost ≤*, narrow the range to where the problem is, or load the snapshot from before. |
