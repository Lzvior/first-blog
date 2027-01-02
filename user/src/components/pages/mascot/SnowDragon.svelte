<script lang="ts">
import type { MascotExpression } from "@/types/features";

export let expression: MascotExpression = "idle";
export let gazeX = 0;
export let gazeY = 0;

$: gx = Math.max(-1, Math.min(1, gazeX));
$: gy = Math.max(-1, Math.min(1, gazeY));
$: pupil = `translate(${(gx * 1.9).toFixed(2)} ${(gy * 1.3).toFixed(2)})`;
$: headTilt = `translate(${(gx * 2.6).toFixed(2)} ${(gy * 2).toFixed(2)}) rotate(${(gx * 1.15).toFixed(2)} 120 150)`;
$: isClosedHappy = expression === "happy" || expression === "eating";
$: showBlush =
	expression === "happy" ||
	expression === "shy" ||
	expression === "proud" ||
	expression === "eating";
</script>

<svg class="snow-dragon" viewBox="0 0 240 300" role="presentation" aria-hidden="true">
	<defs>
		<linearGradient id="dragon-hair" x1="0" y1="0" x2="1" y2="1">
			<stop offset="0" stop-color="#fbfeff" />
			<stop offset="0.48" stop-color="#e4f3f9" />
			<stop offset="1" stop-color="#bad9e7" />
		</linearGradient>
		<linearGradient id="dragon-hair-shade" x1="0" y1="0" x2="0.9" y2="1">
			<stop offset="0" stop-color="#cde5f0" />
			<stop offset="1" stop-color="#8ebbcb" />
		</linearGradient>
		<linearGradient id="dragon-skin" x1="0" y1="0" x2="0.7" y2="1">
			<stop offset="0" stop-color="#fff8f3" />
			<stop offset="1" stop-color="#f5d9d0" />
		</linearGradient>
		<linearGradient id="dragon-coat" x1="0" y1="0" x2="1" y2="1">
			<stop offset="0" stop-color="#263f59" />
			<stop offset="1" stop-color="#132333" />
		</linearGradient>
		<linearGradient id="dragon-horn" x1="0" y1="0" x2="1" y2="1">
			<stop offset="0" stop-color="#f8ffff" />
			<stop offset="0.45" stop-color="#a8d9e7" />
			<stop offset="1" stop-color="#5d96b0" />
		</linearGradient>
		<linearGradient id="dragon-eye" x1="0" y1="0" x2="0.2" y2="1">
			<stop offset="0" stop-color="#54bed1" />
			<stop offset="0.58" stop-color="#237a97" />
			<stop offset="1" stop-color="#173f61" />
		</linearGradient>
		<linearGradient id="dragon-scarf" x1="0" y1="0" x2="1" y2="1">
			<stop offset="0" stop-color="#8fd5dc" />
			<stop offset="1" stop-color="#358493" />
		</linearGradient>
		<filter id="dragon-soft" x="-25%" y="-25%" width="150%" height="150%">
			<feGaussianBlur stdDeviation="5" />
		</filter>
	</defs>

	<ellipse cx="120" cy="286" rx="74" ry="10" fill="#18323f" opacity="0.16" filter="url(#dragon-soft)" />

	<g class="snow-dragon__body">
		<path d="M58 273c2-46 22-70 62-70s60 24 62 70z" fill="url(#dragon-coat)" />
		<path d="M78 234c13-10 25-15 42-15s29 5 42 15l-8 14-18-7-16 8-16-8-18 7z" fill="#eef7fa" opacity="0.86" />
		<path d="M91 211c9 12 49 12 58 0l6 11c-17 17-53 17-70 0z" fill="url(#dragon-scarf)" />
		<path d="M92 228l-13 43 17 2 11-35zM148 228l13 43-17 2-11-35z" fill="#4d99a7" />
		<path d="M103 271h34l6 12H97z" fill="#1b3349" />
		<circle cx="120" cy="251" r="5" fill="#9ad9de" />
		<path d="M120 256v17" stroke="#84c5ce" stroke-width="2" />
	</g>

	<g transform={headTilt} style="transform-origin: 120px 150px">
		<!-- 后发与冰晶龙角 -->
		<path d="M65 110c0-50 25-77 55-77s55 27 55 77c0 31 8 62 15 101-11-12-18-26-23-43-2 27-9 47-20 62 3-30-1-52-12-71-3 23-11 42-25 56 6-27 6-48-1-70-9 15-20 23-34 26 13-17 17-35 12-54-8 10-17 16-29 18 9-11 15-23 17-38z" fill="url(#dragon-hair)" />
		<path d="M76 159c-8 34-10 63-5 91 17-16 28-34 35-55 3 13 7 25 14 37 15-20 22-41 25-66 8 16 17 28 30 38-1-24-6-47-15-69z" fill="url(#dragon-hair-shade)" opacity="0.6" />
		<path d="M80 70c-13-17-16-32-11-47 5 13 14 23 27 29z" fill="url(#dragon-horn)" />
		<path d="M160 70c13-17 16-32 11-47-5 13-14 23-27 29z" fill="url(#dragon-horn)" />
		<path d="M86 62c-5-10-6-21-3-31M154 62c5-10 6-21 3-31" fill="none" stroke="#e7fbff" stroke-width="2" stroke-linecap="round" opacity="0.75" />
		<path d="M58 128c-19-3-31 4-38 20 11-4 20-3 28 4z" fill="url(#dragon-hair)" />
		<path d="M182 128c19-3 31 4 38 20-11-4-20-3-28 4z" fill="url(#dragon-hair)" />
		<path d="M43 132c-11 2-18 9-22 20 7-5 14-6 21-4zM197 132c11 2 18 9 22 20-7-5-14-6-21-4z" fill="#89bccb" />

		<ellipse cx="120" cy="113" rx="55" ry="55" fill="url(#dragon-skin)" />
		<ellipse cx="110" cy="112" rx="45" ry="47" fill="none" stroke="#fff" stroke-width="2" opacity="0.25" />
		<path d="M64 103c3-36 23-59 56-59 30 0 50 18 56 49-17-15-33-23-51-25-7 12-19 22-36 30-5 6-12 12-25 17z" fill="url(#dragon-hair)" />
		<path d="M80 93c10-21 25-33 45-38" fill="none" stroke="#fff" stroke-width="3" stroke-linecap="round" opacity="0.65" />
		<path d="M128 77c-2 16-12 29-31 39M141 77c3 15 1 29-8 43" fill="none" stroke="#b8d8e5" stroke-width="1.5" stroke-linecap="round" opacity="0.65" />
		<path d="M77 63c-1 12 2 22 10 32M162 65c1 11-2 21-9 30" fill="none" stroke="#c2e2ec" stroke-width="2" stroke-linecap="round" opacity="0.75" />

		<!-- 腮红 -->
		<g class="snow-dragon__blush" opacity={showBlush ? 1 : expression === "shy" ? 1 : 0.35}>
			<ellipse cx="83" cy="138" rx="11" ry="5" fill="#ee9a9c" opacity="0.48" />
			<ellipse cx="157" cy="138" rx="11" ry="5" fill="#ee9a9c" opacity="0.48" />
			{#if expression === "shy" || expression === "happy"}
				<path d="m77 134 5 6m-1-8 5 6m68-5 5 6m-1-8 5 6" stroke="#d9797f" stroke-width="1" stroke-linecap="round" opacity="0.55" />
			{/if}
		</g>

		{#if isClosedHappy}
			<g fill="none" stroke="#273b52" stroke-width="3.4" stroke-linecap="round">
				<path d="M84 120c7-10 16-10 23 1" />
				<path d="M133 121c7-11 16-11 23-1" />
			</g>
		{:else if expression === "surprised"}
			<g>
				<ellipse cx="95" cy="119" rx="13" ry="15" fill="#fff" stroke="#3d5268" stroke-width="2.5" />
				<ellipse cx="145" cy="119" rx="13" ry="15" fill="#fff" stroke="#3d5268" stroke-width="2.5" />
				<g transform={pupil}>
					<circle cx="95" cy="120" r="6.2" fill="url(#dragon-eye)" />
					<circle cx="145" cy="120" r="6.2" fill="url(#dragon-eye)" />
					<circle cx="93" cy="117" r="2" fill="#fff" />
					<circle cx="143" cy="117" r="2" fill="#fff" />
				</g>
			</g>
		{:else if expression === "tired"}
			<g fill="none" stroke="#334a61" stroke-width="2.8" stroke-linecap="round">
				<path d="M84 119c7 3 14 3 22 0" />
				<path d="M134 119c8 3 15 3 22 0" />
				<path d="M85 130c7 4 14 4 21 0M134 130c7 4 14 4 21 0" opacity="0.55" />
			</g>
			<path d="M94 137h5m42 0h5" stroke="#718695" stroke-width="1.2" stroke-linecap="round" opacity="0.5" />
		{:else}
			<g>
				{#if expression === "pout"}
					<path d="m84 106 22 5M156 106l-22 5" fill="none" stroke="#42576c" stroke-width="2.8" stroke-linecap="round" />
				{:else if expression === "proud"}
					<path d="m84 104 22 4M156 102l-21 7" fill="none" stroke="#42576c" stroke-width="2.3" stroke-linecap="round" />
				{:else}
					<path d="m91 104 15 2M134 106l15-2" fill="none" stroke="#7a92a3" stroke-width="1.6" stroke-linecap="round" opacity="0.7" />
				{/if}
				<ellipse cx="95" cy="120" rx="10.5" ry="12.5" fill="#fff" stroke="#364c63" stroke-width="2.2" />
				<ellipse cx="145" cy="120" rx="10.5" ry="12.5" fill="#fff" stroke="#364c63" stroke-width="2.2" />
				<g transform={pupil}>
					<ellipse cx="95" cy={expression === "shy" ? 123 : 120} rx="7.2" ry="9" fill="url(#dragon-eye)" />
					<ellipse cx="145" cy={expression === "shy" ? 123 : 120} rx="7.2" ry="9" fill="url(#dragon-eye)" />
					<ellipse cx="95" cy={expression === "shy" ? 123 : 120} rx="3.2" ry="5.2" fill="#102a41" />
					<ellipse cx="145" cy={expression === "shy" ? 123 : 120} rx="3.2" ry="5.2" fill="#102a41" />
					<circle cx="92.4" cy="116.8" r="2.3" fill="#fff" />
					<circle cx="142.4" cy="116.8" r="2.3" fill="#fff" />
				</g>
				{#if expression === "shy"}
					<path d="M82 132c7 4 14 4 21 0M137 132c7 4 14 4 21 0" fill="none" stroke="#e59a9b" stroke-width="1.3" stroke-linecap="round" opacity="0.55" />
				{/if}
				{#if expression === "pout"}
					<path d="M134 118c7 1 12 5 14 11" fill="none" stroke="#718797" stroke-width="1.1" stroke-linecap="round" opacity="0.55" />
				{/if}
			</g>
		{/if}

		<!-- 小鼻子与嘴 -->
		<path d="M118 136c2-2 4-2 5 0" fill="none" stroke="#cb9992" stroke-width="1.5" stroke-linecap="round" />
		{#if expression === "happy"}
			<path d="M108 147c7 12 18 12 25 0z" fill="#a95e69" />
			<path d="M111 150c6 3 13 3 19 0" fill="none" stroke="#f7b5b6" stroke-width="2" stroke-linecap="round" />
		{:else if expression === "shy"}
			<path d="M111 149c4 4 9 4 13 0s8-3 11 1" fill="none" stroke="#a9676f" stroke-width="2" stroke-linecap="round" />
		{:else if expression === "pout"}
			<path d="M111 150c6-5 12-5 18 0" fill="none" stroke="#a9676f" stroke-width="2" stroke-linecap="round" />
			<ellipse cx="109" cy="147" rx="5" ry="4" fill="#f8dcd7" />
		{:else if expression === "surprised"}
			<ellipse cx="120" cy="149" rx="5.4" ry="7" fill="#9e5d68" />
		{:else if expression === "tired"}
			<ellipse cx="120" cy="149" rx="5.5" ry="4.2" fill="#a9676f" opacity="0.75" />
		{:else if expression === "proud"}
			<path d="M111 148c6 5 14 2 20-3" fill="none" stroke="#a9676f" stroke-width="2" stroke-linecap="round" />
		{:else if expression === "eating"}
			<ellipse cx="120" cy="149" rx="8" ry="6" fill="#9c5d68" />
			<ellipse cx="120" cy="151" rx="4" ry="2.5" fill="#e7a2a2" />
			<circle cx="131" cy="153" r="1.6" fill="#d29b6d" />
			<circle cx="108" cy="151" r="1.3" fill="#d29b6d" />
		{:else}
			<path d="M111 147c5 6 13 6 18 0" fill="none" stroke="#a9676f" stroke-width="2" stroke-linecap="round" />
		{/if}
		{#if expression === "eating"}
			<circle cx="133" cy="139" r="4" fill="#f5d9d0" />
		{/if}

		<!-- 表情符号 -->
		{#if expression === "tired"}
			<g fill="none" stroke="#41627a" stroke-width="2.2" stroke-linecap="round" opacity="0.75">
				<path d="M182 77h8l-8 11h9M195 62h5l-5 7h6" />
			</g>
		{:else if expression === "surprised"}
			<path d="M174 88c-7 9-10 15-10 20a10 10 0 0 0 20 0c0-5-3-11-10-20z" fill="#bfe8f4" stroke="#6caec2" stroke-width="1.5" />
			<path d="M169 108c2 4 5 6 9 6" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" opacity="0.75" />
		{:else if expression === "proud"}
			<g fill="#f8df9a">
				<path d="M177 72l3 7 7 3-7 3-3 7-3-7-7-3 7-3z" />
				<path d="M192 91l2 4 4 2-4 2-2 4-2-4-4-2 4-2z" />
			</g>
		{:else if expression === "shy"}
			<g fill="#f6bdc1">
				<path d="M174 72c0-5 7-5 7 0 0-5 7-5 7 0 0 5-7 9-7 9s-7-4-7-9z" />
				<path d="M188 96c0-3 5-3 5 0 0-3 5-3 5 0 0 3-5 6-5 6s-5-3-5-6z" opacity="0.7" />
			</g>
		{/if}
	</g>
</svg>

<style>
	.snow-dragon {
		display: block;
		width: 100%;
		height: auto;
		overflow: visible;
		filter: drop-shadow(0 16px 18px rgba(14, 37, 49, 0.25));
	}
	.snow-dragon__body {
		transform-origin: 120px 286px;
		animation: dragon-breathe 4.8s ease-in-out infinite;
	}
	.snow-dragon__blush {
		transition: opacity 220ms ease;
	}
	@keyframes dragon-breathe {
		0%, 100% { transform: translateY(0); }
		50% { transform: translateY(-2px); }
	}
	@media (prefers-reduced-motion: reduce) {
		.snow-dragon__body { animation: none; }
	}
</style>
