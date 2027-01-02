import { glob } from "astro/loaders";
import type { Loader, LoaderContext } from "astro/loaders";

type RenderArgs = {
	data?: Record<string, unknown>;
};

type RenderFunction = (args: RenderArgs) => Promise<unknown> | unknown;

type EntryType = {
	getRenderFunction?: (
		config: unknown,
	) => Promise<RenderFunction | undefined> | RenderFunction | undefined;
};

type EntryTypesMap = Map<string, EntryType>;

function isEntryTypesMap(value: unknown): value is EntryTypesMap {
	return value instanceof Map;
}

/**
 * 在 glob loader 渲染每条内容之前拦截草稿：
 * 草稿正文仍留在内容集合中供后台/开发模式使用，但生产构建不渲染它，
 * 因此草稿里的图片不会被 Astro 图片管线输出到 _astro，避免从前台泄露。
 */
export function publishedPostsGlob(
	options: Parameters<typeof glob>[0],
): Loader {
	const base = glob(options);
	return {
		name: "published-posts-glob",
		async load(context: LoaderContext) {
			const entryTypes = Reflect.get(context, "entryTypes");
			if (!isEntryTypesMap(entryTypes)) return base.load(context);

			const wrapped = new Map<string, EntryType>();
			for (const [extension, entryType] of entryTypes) {
				const getRenderFunction = entryType.getRenderFunction;
				if (typeof getRenderFunction !== "function") {
					wrapped.set(extension, entryType);
					continue;
				}
				wrapped.set(extension, {
					...entryType,
					async getRenderFunction(config: unknown) {
						const render = await getRenderFunction.call(entryType, config);
						if (typeof render !== "function") return render;
						return async (args: RenderArgs) => {
							if (
								process.env.NODE_ENV === "production" &&
								args?.data?.draft === true
							) {
								return undefined;
							}
							return render(args);
						};
					},
				});
			}

			const nextContext = Object.assign({}, context, {
				entryTypes: wrapped,
			});
			return base.load(nextContext);
		},
	};
}
