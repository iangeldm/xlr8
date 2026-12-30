import gsap from "gsap"
import { ScrollTrigger } from "gsap/ScrollTrigger"
import { $$, $opt, onVisible } from "@/libs/dom"

gsap.registerPlugin(ScrollTrigger)

function initHeroMosaicAnimations(): void {
  const heroSection = $opt<HTMLElement>("#demo")
  const mosaicField = $opt<HTMLElement>("[data-mosaic-field]")
  if (!heroSection || !mosaicField) return

  const parallaxTiles = $$<HTMLElement>("[data-mosaic-parallax]", mosaicField)
  if (parallaxTiles.length === 0) return

  const floatTweens: gsap.core.Tween[] = []

  parallaxTiles.forEach((tile, index) => {
    const scrollY = Number(tile.dataset.scrollY ?? "80")
    const scrollScrub = Number(tile.dataset.scrollScrub ?? "2")
    const scrollRot = Number(tile.dataset.scrollRot ?? "0")

    // Subtle staggered arrival that keeps tiles visible by default without JS
    gsap.from(tile, {
      opacity: 0,
      scale: 0.88,
      duration: 0.95,
      delay: 0.06 + (index % 7) * 0.07,
      ease: "power3.out",
      clearProps: "opacity,scale"
    })

    // Asynchronous lagged downward descent on scroll (each tile has its own
    // travel distance and scrub inertia so none move in sync)
    gsap.to(tile, {
      y: scrollY,
      rotation: scrollRot,
      ease: "none",
      scrollTrigger: {
        trigger: heroSection,
        start: "top top",
        end: "bottom top",
        scrub: scrollScrub
      }
    })

    const floatCard = $opt<HTMLElement>("[data-mosaic-float]", tile)
    if (!floatCard) return

    const floatY = Number(floatCard.dataset.floatY ?? "10")
    const floatX = Number(floatCard.dataset.floatX ?? "4")
    const floatDuration = Number(floatCard.dataset.floatDuration ?? "6")
    const floatPhase = Number(floatCard.dataset.floatPhase ?? "0")
    const floatRot = Number(floatCard.dataset.floatRot ?? "2")
    const baseRot = Number(floatCard.dataset.baseRot ?? "0")

    // Ambient floating loop on the inner card so it composes cleanly with scroll parallax
    const tween = gsap.fromTo(
      floatCard,
      {
        y: -floatY * 0.5,
        x: -floatX * 0.5,
        rotation: baseRot - floatRot * 0.5
      },
      {
        y: floatY * 0.5,
        x: floatX * 0.5,
        rotation: baseRot + floatRot * 0.5,
        duration: floatDuration,
        ease: "sine.inOut",
        repeat: -1,
        yoyo: true
      }
    )

    // Jump to a unique seeded phase so neighboring tiles are completely out of sync
    tween.totalTime(Math.abs(floatPhase) + floatDuration)
    floatTweens.push(tween)
  })

  // Pause ambient floating loops when the hero scrolls out of view
  onVisible(
    heroSection,
    (visible) => {
      floatTweens.forEach((tween) => {
        if (visible) {
          tween.resume()
        } else {
          tween.pause()
        }
      })
    },
    { rootMargin: "120px 0px" }
  )
}

export function initLandingAnimations(): void {
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches
  if (reduced) return

  initHeroMosaicAnimations()

  // Hero entrance choreography
  const heroItems = $$<HTMLElement>('[data-gsap="hero"]')
  if (heroItems.length > 0) {
    gsap.fromTo(
      heroItems,
      { y: 20, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.65,
        stagger: 0.08,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  // Hero Terminal frame reveal
  const terminalFrame = $$<HTMLElement>('[data-gsap="terminal"]')
  if (terminalFrame.length > 0) {
    gsap.fromTo(
      terminalFrame,
      { y: 28, opacity: 0, scale: 0.985 },
      {
        y: 0,
        opacity: 1,
        scale: 1,
        duration: 0.8,
        delay: 0.16,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  // Section scroll reveals
  $$<HTMLElement>('[data-gsap="reveal"]').forEach((el) => {
    gsap.fromTo(
      el,
      { y: 24, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.65,
        ease: "power3.out",
        clearProps: "transform,opacity",
        scrollTrigger: {
          trigger: el,
          start: "top 85%",
          once: true
        }
      }
    )
  })

  // Staggered cards / rows
  $$<HTMLElement>('[data-gsap="stagger-group"]').forEach((group) => {
    const items = $$<HTMLElement>('[data-gsap="stagger-item"]', group)
    if (items.length === 0) return
    gsap.fromTo(
      items,
      { y: 18, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.55,
        stagger: 0.07,
        ease: "power2.out",
        clearProps: "transform,opacity",
        scrollTrigger: {
          trigger: group,
          start: "top 84%",
          once: true
        }
      }
    )
  })

  // Animated horizontal performance bars
  $$<HTMLElement>('[data-gsap="bar"]').forEach((bar) => {
    gsap.fromTo(
      bar,
      { scaleX: 0, transformOrigin: "left center" },
      {
        scaleX: 1,
        duration: 0.85,
        ease: "power3.out",
        scrollTrigger: {
          trigger: bar,
          start: "top 88%",
          once: true
        }
      }
    )
  })
}
