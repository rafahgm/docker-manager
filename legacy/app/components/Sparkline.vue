<script setup lang="ts">
const props = withDefaults(
  defineProps<{ data: number[]; max?: number; width?: number; height?: number }>(),
  { width: 64, height: 20 },
)

const points = computed(() => {
  const d = props.data
  if (!d.length) return ''
  const max = props.max ?? Math.max(...d, 1)
  const stepX = d.length > 1 ? props.width / (d.length - 1) : props.width
  return d
    .map((v, i) => {
      const x = i * stepX
      const y = props.height - (Math.min(Math.max(v, 0), max) / max) * props.height
      return `${x.toFixed(1)},${y.toFixed(1)}`
    })
    .join(' ')
})
</script>

<template>
  <svg :width="width" :height="height" class="inline-block align-middle">
    <polyline
      :points="points"
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linejoin="round"
      stroke-linecap="round"
    />
  </svg>
</template>
