import gsap from "gsap"
import { ScrollTrigger } from "gsap/ScrollTrigger"
import { $$, $opt, onVisible } from "@/libs/dom"

gsap.registerPlugin(ScrollTrigger)

const INITIAL_STAGGER_COUNT = 4

function initBlogHeaderVisual(section: HTMLElement): void {
  const visual = $opt<HTMLElement>("[data-blog-visual]", section)
  if (!visual) return

  const tracks = $$<SVGElement>('[data-blog-gsap="visual-track"]', visual)
  const echoBars = $$<SVGElement>('[data-blog-gsap="visual-echo"]', visual)
  const primaryBars = $$<SVGElement>('[data-blog-gsap="visual-bar"]', visual)
  const cursor = $opt<SVGElement>('[data-blog-gsap="visual-cursor"]', visual)

  if (tracks.length > 0) {
    gsap.fromTo(
      tracks,
      { scaleX: 0, opacity: 0, transformOrigin: "left center" },
      {
        scaleX: 1,
        opacity: 1,
        duration: 0.65,
        stagger: 0.04,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  if (echoBars.length > 0) {
    gsap.fromTo(
      echoBars,
      { scaleX: 0, opacity: 0, transformOrigin: "left center" },
      {
        scaleX: 1,
        opacity: 1,
        duration: 0.45,
        delay: 0.06,
        stagger: 0.03,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  if (primaryBars.length > 0) {
    gsap.fromTo(
      primaryBars,
      { x: -12, scaleX: 0.4, opacity: 0, transformOrigin: "left center" },
      {
        x: 0,
        scaleX: 1,
        opacity: 1,
        duration: 0.52,
        delay: 0.12,
        stagger: 0.035,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  if (cursor) {
    let pulseTween: gsap.core.Tween | null = null

    gsap.fromTo(
      cursor,
      { scaleX: 0, opacity: 0, transformOrigin: "left center" },
      {
        scaleX: 1,
        opacity: 1,
        duration: 0.4,
        delay: 0.34,
        ease: "power3.out",
        clearProps: "transform",
        onComplete: () => {
          pulseTween = gsap.to(cursor, {
            opacity: 0.22,
            duration: 1.15,
            ease: "sine.inOut",
            repeat: -1,
            yoyo: true
          })
        }
      }
    )

    onVisible(
      visual,
      (visible) => {
        if (!pulseTween) return
        if (visible) {
          pulseTween.resume()
        } else {
          pulseTween.pause()
        }
      },
      { rootMargin: "80px 0px" }
    )
  }
}

export function initBlogOverviewAnimations(): void {
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches
  if (reduced) return

  const section = $opt<HTMLElement>("[data-blog-overview]")
  if (!section) return

  initBlogHeaderVisual(section)

  const headerItems = $$<HTMLElement>('[data-blog-gsap="header"]', section)
  if (headerItems.length > 0) {
    gsap.fromTo(
      headerItems,
      { y: 16, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.55,
        stagger: 0.06,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  const cards = $$<HTMLElement>("[data-blog-card]", section)
  const initialCards = cards.slice(0, INITIAL_STAGGER_COUNT)
  if (initialCards.length > 0) {
    gsap.fromTo(
      initialCards,
      { y: 18, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.52,
        delay: 0.2,
        stagger: 0.055,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  cards.slice(INITIAL_STAGGER_COUNT).forEach((card) => {
    gsap.fromTo(
      card,
      { y: 18, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.48,
        ease: "power3.out",
        clearProps: "transform,opacity",
        scrollTrigger: {
          trigger: card,
          start: "top 90%",
          once: true
        }
      }
    )
  })
}

export function initBlogPostAnimations(): void {
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches
  if (reduced) return

  const article = $opt<HTMLElement>("#blog-article")
  if (!article) return

  const topBar = $$<HTMLElement>('[data-blog-gsap="post-top"]', article)
  if (topBar.length > 0) {
    gsap.fromTo(
      topBar,
      { y: 10, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.42,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  const headerItems = $$<HTMLElement>('[data-blog-gsap="post-header"]', article)
  if (headerItems.length > 0) {
    gsap.fromTo(
      headerItems,
      { y: 16, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.52,
        delay: 0.06,
        stagger: 0.055,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  const body = $$<HTMLElement>('[data-blog-gsap="post-body"]', article)
  if (body.length > 0) {
    gsap.fromTo(
      body,
      { y: 16, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.55,
        delay: 0.2,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  const aside = $$<HTMLElement>('[data-blog-gsap="post-aside"]', article)
  if (aside.length > 0) {
    gsap.fromTo(
      aside,
      { y: 14, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.55,
        delay: 0.26,
        ease: "power3.out",
        clearProps: "transform,opacity"
      }
    )
  }

  $$<HTMLElement>('[data-blog-gsap="post-reveal"]', article).forEach((el) => {
    gsap.fromTo(
      el,
      { y: 18, opacity: 0 },
      {
        y: 0,
        opacity: 1,
        duration: 0.5,
        ease: "power3.out",
        clearProps: "transform,opacity",
        scrollTrigger: {
          trigger: el,
          start: "top 88%",
          once: true
        }
      }
    )
  })
}
