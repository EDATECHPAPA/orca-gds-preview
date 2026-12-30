import { register } from 'node:module'

register(new URL('./ts-loader-hooks.mjs', import.meta.url), import.meta.url)
