import { sveltekit } from '@sveltejs/kit/vite';
import adapter from '@sveltejs/adapter-vercel';

/** @type {import('vite').UserConfig} */
const config = {
	plugins: [sveltekit({ adapter: adapter() })]
};

export default config;
