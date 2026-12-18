/* progress.c - show loading progress (Bootra patched)
 *
 * Based on GRUB 2.12 grub-core/lib/progress.c (GPLv3+).
 *
 * Bootra change: when GRUB loads boot.wim from inside an ISO image,
 * the read hook fires for two files. The boot.wim hook knows the
 * correct total (boot.wim size) but only fires at huge agglomerate
 * boundaries, so it barely updates. The underlying .iso hook fires
 * frequently, but stock GRUB measures it against the whole ISO
 * size while only boot.wim is read, so it tops out near 10%.
 *
 * This version learns the total from the boot.wim hook, then counts
 * bytes on the .iso hook against that total, drawing a filling bar
 * with a truthful percentage that reaches 100% when boot.wim is
 * fully read. Small files (wimboot, injected ini/helper) get no bar.
 */

#include <grub/types.h>
#include <grub/time.h>
#include <grub/term.h>
#include <grub/dl.h>
#include <grub/misc.h>
#include <grub/normal.h>
#include <grub/net.h>

GRUB_MOD_LICENSE ("GPLv3+");

#define UPDATE_INTERVAL 250
/* Only large loads (boot.wim) get a bar; wimboot and the injected
   ini/cmd files are far below this.  */
#define MIN_PROGRESS_SIZE (8 * 1024 * 1024)

static grub_uint64_t bootra_total;
static grub_uint64_t bootra_done_bytes;
static grub_uint64_t bootra_last_time;
static grub_uint64_t bootra_last_bytes;
static grub_uint64_t bootra_est_speed;
static grub_uint64_t bootra_last_render;

static int
name_ends_with_iso (const char *name)
{
  grub_size_t len;
  const char *ext;
  int i;

  if (!name)
    return 0;
  len = grub_strlen (name);
  if (len < 4)
    return 0;
  ext = name + len - 4;
  if (ext[0] != '.')
    return 0;
  for (i = 1; i < 4; i++)
    {
      char c = ext[i];
      if (c >= 'A' && c <= 'Z')
	c = c - 'A' + 'a';
      if (c != "iso"[i - 1])
	return 0;
    }
  return 1;
}

static void
bootra_render (unsigned long long percent, int done)
{
  struct grub_term_output *term;
  grub_uint64_t now = grub_get_time_ms ();

  if (bootra_last_time && now - bootra_last_time >= 10
      && bootra_done_bytes > bootra_last_bytes)
    {
      /* Bytes per second for GRUB_HUMAN_SIZE_SPEED:
	 delta_bytes * 1000 / delta_ms.  Split the division so a
	 large delta cannot overflow 64 bits when scaled by 1000:
	 (delta / dt) * 1000 + ((delta % dt) * 1000) / dt, where the
	 remainder is smaller than dt (a millisecond interval), so
	 remainder * 1000 cannot overflow either.  */
      grub_uint64_t delta = bootra_done_bytes - bootra_last_bytes;
      grub_uint64_t dt = now - bootra_last_time;
      grub_uint64_t rem;
      grub_uint64_t cur = grub_divmod64 (delta, dt, &rem) * 1000ULL
	+ grub_divmod64 (rem * 1000ULL, dt, 0);
      if (bootra_est_speed)
	bootra_est_speed = (bootra_est_speed * 3 + cur) >> 2;
      else
	bootra_est_speed = cur;
    }
  bootra_last_time = now;
  bootra_last_bytes = bootra_done_bytes;
  bootra_last_render = now;

  FOR_ACTIVE_TERM_OUTPUTS (term)
    {
      static char buffer[96];
      unsigned width = grub_term_width (term);
      unsigned bar = (width >= 72 || width == 0) ? 40 : 24;
      unsigned filled = (unsigned) (percent * bar / 100);
      unsigned i;
      char *ptr = buffer;

      grub_snprintf (ptr, sizeof (buffer), "\r  [");
      ptr += grub_strlen (ptr);
      for (i = 0; i < bar; i++)
	*ptr++ = (i < filled) ? '#' : '-';
      grub_snprintf (ptr, sizeof (buffer) - (ptr - buffer),
		     "] %3llu%%  %s",
		     percent,
		     bootra_est_speed
		     ? grub_get_human_size (bootra_est_speed,
					    GRUB_HUMAN_SIZE_SPEED)
		     : "");
      ptr += grub_strlen (ptr);
      /* Pad with spaces so a shorter speed string does not leave
	 leftovers from the previous render, but never past the
	 terminal width: wrapping would put each render on a new
	 line instead of overwriting the bar.  */
      {
	grub_ssize_t pad = 66;
	if (width && pad > (grub_ssize_t) width - 1)
	  pad = width - 1;
	while (ptr - buffer < pad
	       && ptr - buffer < (grub_ssize_t) sizeof (buffer) - 1)
	  *ptr++ = ' ';
      }
      if (done)
	*ptr++ = '\n';
      *ptr = '\0';
      /* Print directly through the terminal, not grub_puts_terminal:
	 its bidi layer turns the leading carriage return into a
	 line break, which would put every render on a new line.  */
      {
	const char *p;
	for (p = buffer; *p; p++)
	  {
	    struct grub_unicode_glyph c;
	    grub_memset (&c, 0, sizeof (c));
	    c.base = (grub_uint8_t) *p;
	    c.estimated_width = 1;
	    term->putchar (term, &c);
	  }
      }
      if (term->refresh)
	term->refresh (term);
    }
}

static grub_err_t
grub_file_progress_hook_real (grub_disk_addr_t sector __attribute__ ((unused)),
                              unsigned offset __attribute__ ((unused)),
                              unsigned length,
			      char *buf __attribute__ ((unused)), void *data)
{
  static int call_depth = 0;
  grub_file_t file = data;
  const char *e;
  unsigned long long percent;
  grub_uint64_t now;

  file->progress_offset += length;

  if (call_depth)
    return GRUB_ERR_NONE;

  e = grub_env_get ("enable_progress_indicator");
  if (e && e[0] == '0')
    return GRUB_ERR_NONE;

  if (name_ends_with_iso (file->name))
    {
      /* Frequent hook: count bytes against the boot.wim total
	 learned from the boot.wim hook.  */
      if (!bootra_total)
	return GRUB_ERR_NONE;
      bootra_done_bytes += length;
      percent = grub_divmod64 (100 * bootra_done_bytes, bootra_total, 0);
      if (percent > 99)
	percent = 99;
    }
  else if (file->size >= MIN_PROGRESS_SIZE)
    {
      /* boot.wim hook: learn the total, detect completion.  */
      if (bootra_total != (grub_uint64_t) file->size)
	{
	  bootra_total = file->size;
	  bootra_done_bytes = 0;
	  bootra_last_time = 0;
	  bootra_last_bytes = 0;
	  bootra_est_speed = 0;
	  bootra_last_render = 0;
	}
      if (file->progress_offset >= file->size)
	{
	  call_depth = 1;
	  bootra_done_bytes = bootra_total;
	  bootra_render (100, 1);
	  call_depth = 0;
	  bootra_total = 0;
	  bootra_done_bytes = 0;
	  return GRUB_ERR_NONE;
	}
      percent = bootra_total
	? grub_divmod64 (100 * bootra_done_bytes, bootra_total, 0) : 0;
      if (percent > 99)
	percent = 99;
    }
  else
    return GRUB_ERR_NONE;

  now = grub_get_time_ms ();
  if (bootra_last_render
      && now - bootra_last_render <= UPDATE_INTERVAL)
    return GRUB_ERR_NONE;

  call_depth = 1;
  bootra_render (percent, 0);
  call_depth = 0;
  return GRUB_ERR_NONE;
}

GRUB_MOD_INIT(progress)
{
  grub_file_progress_hook = grub_file_progress_hook_real;
}

GRUB_MOD_FINI(progress)
{
  grub_file_progress_hook = 0;
}
