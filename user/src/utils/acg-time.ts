export interface CountdownParts {
	days: number;
	hours: number;
	minutes: number;
	seconds: number;
	totalMs: number;
}

type ZonedParts = {
	year: number;
	month: number;
	day: number;
	hour: number;
	minute: number;
	second: number;
};

const formatterCache = new Map<string, Intl.DateTimeFormat>();

function formatter(timeZone: string): Intl.DateTimeFormat {
	let cached = formatterCache.get(timeZone);
	if (!cached) {
		cached = new Intl.DateTimeFormat("en-GB", {
			timeZone,
			year: "numeric",
			month: "2-digit",
			day: "2-digit",
			hour: "2-digit",
			minute: "2-digit",
			second: "2-digit",
			hourCycle: "h23",
		});
		formatterCache.set(timeZone, cached);
	}
	return cached;
}

export function getZonedParts(date: Date, timeZone: string): ZonedParts {
	const parts = formatter(timeZone).formatToParts(date);
	const read = (type: Intl.DateTimeFormatPartTypes): number =>
		Number(parts.find((part) => part.type === type)?.value ?? 0);
	return {
		year: read("year"),
		month: read("month"),
		day: read("day"),
		hour: read("hour"),
		minute: read("minute"),
		second: read("second"),
	};
}

/**
 * 把某个 IANA 时区里的墙上时间换算回 UTC。固定点迭代两轮，
 * 足以处理常见夏令时偏移，并避免把服务器本地时区带进计算。
 */
function zonedDateTimeToUtc(
	year: number,
	month: number,
	day: number,
	hour: number,
	minute: number,
	timeZone: string,
): Date {
	const targetAsUtc = Date.UTC(year, month - 1, day, hour, minute, 0);
	let guess = targetAsUtc;
	for (let attempt = 0; attempt < 3; attempt += 1) {
		const parts = getZonedParts(new Date(guess), timeZone);
		const actualAsUtc = Date.UTC(
			parts.year,
			parts.month - 1,
			parts.day,
			parts.hour,
			parts.minute,
			parts.second,
		);
		const diff = targetAsUtc - actualAsUtc;
		if (Math.abs(diff) < 500) break;
		guess += diff;
	}
	return new Date(guess);
}

export function nextDailyReset(
	rule: { timezone: string; hour: number; minute: number },
	nowMs = Date.now(),
): Date | null {
	try {
		const timeZone = rule.timezone || "Asia/Shanghai";
		const hour = Math.min(23, Math.max(0, Math.trunc(rule.hour)));
		const minute = Math.min(59, Math.max(0, Math.trunc(rule.minute)));
		const now = new Date(nowMs);
		const local = getZonedParts(now, timeZone);
		for (let offset = 0; offset <= 2; offset += 1) {
			const day = new Date(
				Date.UTC(local.year, local.month - 1, local.day + offset),
			);
			const target = zonedDateTimeToUtc(
				day.getUTCFullYear(),
				day.getUTCMonth() + 1,
				day.getUTCDate(),
				hour,
				minute,
				timeZone,
			);
			if (target.getTime() > nowMs) return target;
		}
		return null;
	} catch {
		return null;
	}
}

export function countdownTo(
	target: Date | null,
	nowMs = Date.now(),
): CountdownParts | null {
	if (!target) return null;
	const totalMs = Math.max(0, target.getTime() - nowMs);
	const totalSeconds = Math.floor(totalMs / 1000);
	return {
		days: Math.floor(totalSeconds / 86400),
		hours: Math.floor((totalSeconds % 86400) / 3600),
		minutes: Math.floor((totalSeconds % 3600) / 60),
		seconds: totalSeconds % 60,
		totalMs,
	};
}

export function formatCountdown(parts: CountdownParts | null): string {
	if (!parts) return "";
	const pad = (value: number) => String(value).padStart(2, "0");
	if (parts.days > 0)
		return `${parts.days}天 ${pad(parts.hours)}:${pad(parts.minutes)}:${pad(parts.seconds)}`;
	return `${pad(parts.hours)}:${pad(parts.minutes)}:${pad(parts.seconds)}`;
}
