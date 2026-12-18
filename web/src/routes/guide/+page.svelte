<h1>Shortwave Guide</h1>
<p class="muted">
	A plain-language starting point for listening with an SDR: what is out there, when to hear it,
	and what actually matters (mostly the antenna).
</p>

<section class="panel">
	<h2>The one-sentence version</h2>
	<p>
		Shortwave (HF, 3–30 MHz) signals bounce off the ionosphere, so a modest receiver and a length
		of wire can hear stations from the other side of the planet — but which frequencies work
		changes with the time of day, the season, and the Sun. Half the hobby is learning that rhythm;
		the other half is writing down what you heard, which is what the logbook is for.
	</p>
</section>

<section class="panel">
	<h2>Getting started with an SDR</h2>
	<ul>
		<li>
			<strong>Receiver.</strong> An RTL-SDR Blog V4 is the usual first step and covers HF with its
			built-in upconverter. An Airspy HF+ Discovery or SDRplay RSPdx is quieter and better on weak
			HF signals if you get hooked. The spectrum view overlays each receiver's coverage so you can
			see what yours can actually reach.
		</li>
		<li>
			<strong>Software.</strong> SDR# (Windows), SDR++ or GQRX (Linux/macOS) show you a waterfall:
			frequency across, time down, brightness for signal strength. Tune by clicking on signals,
			which is exactly the habit the Spectrum Explorer is built around.
		</li>
		<li>
			<strong>Modes.</strong> Broadcasters use AM. Hams use SSB (USB above 10 MHz, LSB below, by
			convention), CW (Morse), and digital modes like FT8 — which you will find as a dense block
			of tones at places like 7.074 and 14.074 MHz, decodable with WSJT-X.
		</li>
		<li>
			<strong>First targets.</strong> Time stations are the friendliest signals on the dial: CHU
			(Ottawa) on 3.330, 7.850 and 14.670 MHz, and WWV/WWVH on 2.5, 5, 10, 15 and 20 MHz. If you
			can hear those, your setup works, and which ones are audible tells you what the ionosphere is
			doing right now.
		</li>
	</ul>
</section>

<section class="panel">
	<h2>What to hear where</h2>
	<table>
		<thead>
			<tr><th>Where</th><th>What</th><th>When</th></tr>
		</thead>
		<tbody>
			<tr>
				<td class="mono">530–1700 kHz</td>
				<td>AM broadcast; distant stations roll in after dark</td>
				<td>Night</td>
			</tr>
			<tr>
				<td class="mono">3.5–4.0 MHz</td>
				<td>80 m amateur: regional nets, evening SSB</td>
				<td>Evening / night</td>
			</tr>
			<tr>
				<td class="mono">5.9–6.2 MHz</td>
				<td>49 m shortwave broadcast</td>
				<td>Evening</td>
			</tr>
			<tr>
				<td class="mono">7.0–7.3 MHz</td>
				<td>40 m amateur: CW low, SSB high, FT8 at 7.074</td>
				<td>Most of the day</td>
			</tr>
			<tr>
				<td class="mono">9.4–9.9 MHz</td>
				<td>31 m broadcast, the classic evening band</td>
				<td>Evening</td>
			</tr>
			<tr>
				<td class="mono">11.6–12.1 MHz</td>
				<td>25 m broadcast</td>
				<td>Day / evening</td>
			</tr>
			<tr>
				<td class="mono">14.0–14.35 MHz</td>
				<td>20 m amateur: worldwide DX, FT8 at 14.074</td>
				<td>Day into evening</td>
			</tr>
			<tr>
				<td class="mono">15.1–15.8 MHz</td>
				<td>19 m broadcast</td>
				<td>Day</td>
			</tr>
			<tr>
				<td class="mono">21.0–21.45 MHz</td>
				<td>15 m amateur DX when the Sun cooperates</td>
				<td>Day, solar maximum</td>
			</tr>
			<tr>
				<td class="mono">118–137 MHz</td>
				<td>Airband: pilots and controllers, AM</td>
				<td>Whenever planes fly</td>
			</tr>
			<tr>
				<td class="mono">144.39 MHz</td>
				<td>APRS packet beacons</td>
				<td>Always</td>
			</tr>
			<tr>
				<td class="mono">162.4–162.55 MHz</td>
				<td>Weatheradio Canada / NOAA weather</td>
				<td>Always</td>
			</tr>
			<tr>
				<td class="mono">1090 MHz</td>
				<td>ADS-B aircraft transponders (decode, don't listen)</td>
				<td>Always</td>
			</tr>
		</tbody>
	</table>
</section>

<section class="panel">
	<h2>Propagation basics</h2>
	<ul>
		<li>
			<strong>Day favours high frequencies, night favours low ones.</strong> Sunlight ionizes the
			upper atmosphere and also creates an absorbing lower layer. By day, higher HF (14–28 MHz)
			reflects well and lower HF gets absorbed; after dark the absorption vanishes, 3–7 MHz opens
			up for long distances, and the top of HF closes.
		</li>
		<li>
			<strong>The grey line is magic.</strong> Around sunrise and sunset, paths along the
			day/night terminator often support remarkable DX, especially on the low bands.
		</li>
		<li>
			<strong>Solar cycle.</strong> Sunspot numbers rise and fall over roughly 11 years. Near solar
			maximum, 15/12/10 m open worldwide; near minimum, you live on 40/80 m and broadcast bands.
		</li>
		<li>
			<strong>Sporadic-E.</strong> In late spring and summer, dense patches in the E layer reflect
			50 MHz (6 m) and occasionally FM broadcast and even 2 m over 1,000–2,000 km, appearing and
			vanishing in minutes. The magic band earns its name.
		</li>
		<li>
			<strong>Check before you tune.</strong> WWV/CHU audibility, the FT8 watering holes, and the
			broadcast bands are a free propagation report. Log what you hear with the time — patterns
			show up in your own logbook within a few weeks.
		</li>
	</ul>
</section>

<section class="panel">
	<h2>Antenna notes</h2>
	<ul>
		<li>
			<strong>Wire beats receiver.</strong> A 10–20 m length of wire outside, up as high as you can
			get it, will outperform any receiver upgrade on a whip indoors. For receiving, exact length
			and SWR barely matter.
		</li>
		<li>
			<strong>Noise is the enemy, not sensitivity.</strong> Modern houses are full of switching
			power supplies, LED lighting and networking gear that raise the noise floor, especially below
			10 MHz. Getting the antenna away from the house, and feeding it with coax, helps more than
			anything else. A 9:1 unun at the wire and a ground or counterpoise is a good simple start.
		</li>
		<li>
			<strong>Loops for small spaces.</strong> A small tuned or amplified magnetic loop (even
			indoors, rotatable) rejects local electric-field noise and can be rotated to null an
			interferer. Excellent for AM broadcast and NDB hunting.
		</li>
		<li>
			<strong>VHF/UHF is line-of-sight.</strong> Height wins. A simple vertical or discone on the
			roof hears airband, repeaters, weather radio and ADS-B far better than anything at desk
			level.
		</li>
		<li>
			<strong>Safety.</strong> Never put an antenna where it can fall onto power lines, disconnect
			during thunderstorms, and ground outdoor antennas properly. Receiving antennas still collect
			lightning energy.
		</li>
	</ul>
</section>

<section class="panel">
	<h2>Keeping a log worth rereading</h2>
	<p>
		Log the time (UTC makes comparing across days and seasons sane), frequency, mode, station or
		callsign, a signal report, and which receiver and antenna you used. Notes like "grey line to
		Japan, fading fast" are what turn a list into a propagation diary. Export ADIF if you later
		want the entries in ham logbook software; CSV if you want to graph them yourself.
	</p>
</section>

<style>
	section {
		margin-bottom: 1rem;
	}

	li {
		margin-bottom: 0.6rem;
		line-height: 1.55;
	}

	p {
		line-height: 1.55;
	}
</style>
