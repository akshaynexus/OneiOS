// SPDX-License-Identifier: GPL-2.0 OR MIT
/*
 * oneios_xhmap: one VMA per iOS task instead of one per map (runtime/xhmap/README.md, docs/booter.md 2.2).
 *
 * xnuhost opens /proc/oneios_xhmap and binds the guest RAM memfd to it (XH_BIND). Each task's stub maps the file once,
 * MAP_SHARED over its whole iOS range; XNU's maps, unmaps and protects then become ioctls on that one VMA:
 *   XH_MAP:  the range's page table entries cleared, then each 4 KiB page of the memfd put in with the given
 *            protection (vmf_insert_pfn_prot; special entries of a VM_PFNMAP VMA, the module holds the page);
 *   XH_ZAP:  the range's entries cleared (an unmap, and a protect: XNU fills again what is touched, as after the trim);
 *            with a read-only protection (read, not write: the guest kernel's 0149 oneios-protect-keep-read) the
 *            present entries are put back with it instead (xh_keep), so the pages stay mapped for reading;
 *   XH_STATS: one counter.
 * A touch where no entry is gives SIGSEGV (the fault handlers below), as a hole in the address space did before.
 * No user memory is read or written: every argument is in the ioctl's two registers.
 *
 * Built against the phone's own kernel headers (its kheaders.ko) by `oneios-tool build xhmap`; the CRCs and the
 * vermagic come from runtime/xhmap/kabi/<build>.txt. Only symbols that GKI leaves to unsigned modules are used.
 */
#include <linux/module.h>
#include <linux/mm.h>
#include <linux/fs.h>
#include <linux/file.h>
#include <linux/proc_fs.h>
#include <linux/shmem_fs.h>
#include <linux/vmalloc.h>
#include <linux/magic.h>
#include <asm/cacheflush.h>

#define XH_MAGIC 0xA5u
#define XH_BIND 0u
#define XH_MAP 1u
#define XH_ZAP 2u
#define XH_STATS 3u
/* cmd: [31:24] XH_MAGIC, [23:22] op, [21:19] prot (1 read, 2 write, 4 exec), [18:0] pages.
 * arg: XH_MAP/XH_ZAP [26:0] va >> 12, [63:27] memfd offset >> 12; XH_BIND the memfd; XH_STATS the counter's index. */
#define XH_OP(cmd) (((cmd) >> 22) & 3u)
#define XH_PROT(cmd) (((cmd) >> 19) & 7u)
#define XH_PAGES(cmd) ((cmd) & 0x7ffffu)

enum { XH_PINNED, XH_MAPS, XH_ZAPS, XH_VMAS, XH_FAILS, XH_NSTATS };

struct xh_state {
	atomic_t users; /* the binding file, and each VMA */
	struct file *memfd;
	unsigned long npages;
	atomic64_t stats[XH_NSTATS];
	struct page *pages[]; /* each memfd page the first time it is mapped, held until the end */
};

static const struct vm_operations_struct xh_vm_ops;

static void xh_put(struct xh_state *s)
{
	unsigned long i;

	if (!atomic_dec_and_test(&s->users))
		return;
	for (i = 0; i < s->npages; i++)
		if (s->pages[i])
			folio_put(page_folio(s->pages[i]));
	fput(s->memfd);
	vfree(s);
}

/* The memfd's page at `index`, held by the module from its first map on. */
static struct page *xh_page(struct xh_state *s, unsigned long index)
{
	struct page *page = READ_ONCE(s->pages[index]);
	struct address_space *mapping;

	if (page)
		return page;
	mapping = s->memfd->f_mapping;
	page = shmem_read_mapping_page_gfp(mapping, index, mapping_gfp_mask(mapping));
	if (IS_ERR(page))
		return page;
	if (cmpxchg(&s->pages[index], NULL, page) != NULL) {
		folio_put(page_folio(page));
		return s->pages[index];
	}
	atomic64_inc(&s->stats[XH_PINNED]);
	return page;
}

/* What set_pte_at does for an executable page that is not special: the data cache cleaned and the instruction cache
 * invalidated once for the folio (PG_dcache_clean), as the memfd mmap's page tables had it. */
static void xh_sync_exec(struct page *page)
{
	struct folio *folio = page_folio(page);
	unsigned long start;

	if (test_bit(PG_dcache_clean, &folio->flags))
		return;
	start = (unsigned long)folio_address(folio);
	caches_clean_inval_pou(start, start + folio_size(folio));
	set_bit(PG_dcache_clean, &folio->flags);
}

/*
 * XH_ZAP with a protection that has read and not write (xnuhost's protect order, the guest kernel's 0149
 * oneios-protect-keep-read): the range's present entries are put back with that protection, a batch at a time (the
 * pfns read, the batch cleared, each put in again), so a page made read-only stays mapped for reading; absent entries
 * stay absent. mmap_lock held for writing. 0 or a negative errno (the caller clears the range then).
 */
#define XH_KEEP_BATCH 64
static long xh_keep(struct vm_area_struct *vma, unsigned long va, unsigned long n, unsigned int prot, pgprot_t pgprot)
{
	unsigned long pfns[XH_KEEP_BATCH];
	unsigned long at, i, k;

	for (at = 0; at < n; at += k) {
		k = n - at < XH_KEEP_BATCH ? n - at : XH_KEEP_BATCH;
		for (i = 0; i < k; i++) {
			unsigned long addr = va + ((at + i) << PAGE_SHIFT);
			spinlock_t *ptl;
			pte_t *ptep, pte;

			pfns[i] = 0;
			if (follow_pte(vma->vm_mm, addr, &ptep, &ptl))
				continue;
			pte = ptep_get(ptep);
			if (pte_present(pte))
				pfns[i] = pte_pfn(pte);
			pte_unmap_unlock(ptep, ptl);
		}
		zap_vma_ptes(vma, va + (at << PAGE_SHIFT), k << PAGE_SHIFT);
		for (i = 0; i < k; i++) {
			vm_fault_t r;

			if (!pfns[i])
				continue;
			if (prot & 4)
				xh_sync_exec(pfn_to_page(pfns[i]));
			r = vmf_insert_pfn_prot(vma, va + ((at + i) << PAGE_SHIFT), pfns[i], pgprot);
			if (r != VM_FAULT_NOPAGE)
				return r == VM_FAULT_OOM ? -ENOMEM : -EFAULT;
		}
	}
	return 0;
}

static long xh_range(struct xh_state *s, unsigned int cmd, unsigned long arg)
{
	struct mm_struct *mm = current->mm;
	unsigned long va = (arg & ((1ul << 27) - 1)) << PAGE_SHIFT;
	unsigned long first = arg >> 27;
	unsigned long n = XH_PAGES(cmd);
	unsigned long size = n << PAGE_SHIFT;
	unsigned int prot = XH_OP(cmd) == XH_MAP ? XH_PROT(cmd) : 0;
	/* a protect to read-only (read, not write): the present entries kept with it (xh_keep) */
	unsigned int keep = XH_OP(cmd) == XH_ZAP && (XH_PROT(cmd) & 3) == 1 ? XH_PROT(cmd) : 0;
	struct vm_area_struct *vma;
	unsigned long i, flags = VM_SHARED;
	long ret = 0;
	pgprot_t pgprot;

	if (!mm || !n)
		return -EINVAL;
	if (prot && (first >= s->npages || n > s->npages - first))
		return -EINVAL;
	if ((prot | keep) & 1)
		flags |= VM_READ;
	if (prot & 2)
		flags |= VM_WRITE;
	if ((prot | keep) & 4)
		flags |= VM_EXEC;
	pgprot = vm_get_page_prot(flags);
	/* Written: one order at a time in a task, as mmap's own lock made them (an insert never replaces an entry). */
	down_write(&mm->mmap_lock);
	vma = find_vma(mm, va);
	if (!vma || vma->vm_ops != &xh_vm_ops || vma->vm_private_data != s || va < vma->vm_start ||
	    size > vma->vm_end - va) {
		ret = -EFAULT;
		goto out;
	}
	if (keep) {
		ret = xh_keep(vma, va, n, keep, pgprot);
		atomic64_inc(&s->stats[XH_ZAPS]);
		if (ret) {
			zap_vma_ptes(vma, va, size); /* the flush, as before */
			atomic64_inc(&s->stats[XH_FAILS]);
		}
		goto out;
	}
	zap_vma_ptes(vma, va, size);
	atomic64_inc(&s->stats[prot ? XH_MAPS : XH_ZAPS]);
	for (i = 0; prot && i < n; i++) {
		struct page *page = xh_page(s, first + i);
		vm_fault_t r;

		if (IS_ERR(page)) {
			ret = PTR_ERR(page);
			break;
		}
		if (prot & 4)
			xh_sync_exec(page);
		r = vmf_insert_pfn_prot(vma, va + (i << PAGE_SHIFT), page_to_pfn(page), pgprot);
		if (r != VM_FAULT_NOPAGE) {
			ret = r == VM_FAULT_OOM ? -ENOMEM : -EFAULT;
			break;
		}
	}
	if (ret) {
		zap_vma_ptes(vma, va, size); /* nothing half made */
		atomic64_inc(&s->stats[XH_FAILS]);
	}
out:
	up_write(&mm->mmap_lock);
	return ret;
}

static long xh_bind(struct file *file, unsigned long fd)
{
	struct file *memfd;
	struct xh_state *s;
	unsigned long npages;
	loff_t size;

	if (READ_ONCE(file->private_data))
		return -EBUSY;
	memfd = fget(fd);
	if (!memfd)
		return -EBADF;
	size = i_size_read(file_inode(memfd));
	/* shmem only (a memfd): shmem_read_mapping_page_gfp reads no other kind of file. */
	if (file_inode(memfd)->i_sb->s_magic != TMPFS_MAGIC || size <= 0 || (size & ~PAGE_MASK)) {
		fput(memfd);
		return -EINVAL;
	}
	npages = size >> PAGE_SHIFT;
	s = vzalloc(sizeof(*s) + npages * sizeof(s->pages[0]));
	if (!s) {
		fput(memfd);
		return -ENOMEM;
	}
	atomic_set(&s->users, 1);
	s->memfd = memfd;
	s->npages = npages;
	if (cmpxchg(&file->private_data, NULL, s) != NULL) {
		fput(memfd);
		vfree(s);
		return -EBUSY;
	}
	return 0;
}

static long xh_ioctl(struct file *file, unsigned int cmd, unsigned long arg)
{
	struct xh_state *s = READ_ONCE(file->private_data);

	if ((cmd >> 24) != XH_MAGIC)
		return -ENOTTY;
	if (XH_OP(cmd) == XH_BIND)
		return xh_bind(file, arg);
	if (!s)
		return -ENODEV;
	if (XH_OP(cmd) == XH_STATS)
		return arg < XH_NSTATS ? (long)atomic64_read(&s->stats[arg]) : -EINVAL;
	return xh_range(s, cmd, arg);
}

static vm_fault_t xh_fault(struct vm_fault *vmf)
{
	return VM_FAULT_SIGSEGV; /* no entry: a hole, as before */
}

static vm_fault_t xh_pfn_mkwrite(struct vm_fault *vmf)
{
	return VM_FAULT_SIGSEGV; /* a write to a read-only entry: XNU's protection fault */
}

static int xh_may_split(struct vm_area_struct *vma, unsigned long addr)
{
	return -EINVAL; /* one VMA, whole: only a munmap of all of it ends it */
}

static int xh_mremap(struct vm_area_struct *vma)
{
	return -EINVAL;
}

static void xh_vm_open(struct vm_area_struct *vma)
{
	struct xh_state *s = vma->vm_private_data;

	/* Cannot fail: the VMA being copied holds a reference already. */
	if (!try_module_get(THIS_MODULE))
		return;
	atomic_inc(&s->users);
	atomic64_inc(&s->stats[XH_VMAS]);
}

static void xh_vm_close(struct vm_area_struct *vma)
{
	struct xh_state *s = vma->vm_private_data;

	atomic64_dec(&s->stats[XH_VMAS]);
	xh_put(s);
	module_put(THIS_MODULE);
}

/* /proc/PID/mem (access_remote_vm) where get_user_pages cannot go, a VM_PFNMAP VMA: xnuhost's reads of a task's
 * memory (the stacks of `log stacks`, the kernel's copies) go through the page the entry names, which the module holds. */
static int xh_access(struct vm_area_struct *vma, unsigned long addr, void *buf, int len, int write)
{
	unsigned long off = addr & ~PAGE_MASK;
	spinlock_t *ptl;
	pte_t *ptep, pte;
	void *at;

	if (len <= 0)
		return 0;
	if (len > PAGE_SIZE - off)
		len = PAGE_SIZE - off;
	if (follow_pte(vma->vm_mm, addr, &ptep, &ptl))
		return -EINVAL;
	pte = ptep_get(ptep);
	if (!pte_present(pte) || (write && !pte_write(pte))) {
		pte_unmap_unlock(ptep, ptl);
		return -EINVAL;
	}
	at = page_address(pfn_to_page(pte_pfn(pte))) + off;
	if (write)
		memcpy(at, buf, len);
	else
		memcpy(buf, at, len);
	pte_unmap_unlock(ptep, ptl);
	return len;
}

static const char *xh_name(struct vm_area_struct *vma)
{
	return "[oneios_xhmap]";
}

static const struct vm_operations_struct xh_vm_ops = {
	.open = xh_vm_open,
	.close = xh_vm_close,
	.may_split = xh_may_split,
	.mremap = xh_mremap,
	.fault = xh_fault,
	.pfn_mkwrite = xh_pfn_mkwrite,
	.access = xh_access,
	.name = xh_name,
};

static int xh_mmap(struct file *file, struct vm_area_struct *vma)
{
	struct xh_state *s = READ_ONCE(file->private_data);

	if (!s)
		return -ENODEV;
	if (!(vma->vm_flags & VM_SHARED) || (vma->vm_flags & VM_EXEC) || vma->vm_pgoff)
		return -EINVAL;
	if (!try_module_get(THIS_MODULE))
		return -ENODEV;
	vm_flags_mod(vma, VM_PFNMAP | VM_DONTEXPAND | VM_DONTDUMP | VM_DONTCOPY, VM_MAYEXEC);
	vma->vm_ops = &xh_vm_ops;
	vma->vm_private_data = s;
	atomic_inc(&s->users);
	atomic64_inc(&s->stats[XH_VMAS]);
	return 0;
}

static int xh_release(struct inode *inode, struct file *file)
{
	struct xh_state *s = file->private_data;

	if (s)
		xh_put(s);
	return 0;
}

static const struct proc_ops xh_proc_ops = {
	.proc_ioctl = xh_ioctl,
	.proc_mmap = xh_mmap,
	.proc_release = xh_release,
};

static struct proc_dir_entry *xh_entry;

static int __init xh_init(void)
{
	xh_entry = proc_create("oneios_xhmap", 0600, NULL, &xh_proc_ops);
	if (!xh_entry)
		return -ENOMEM;
	pr_info("oneios_xhmap: /proc/oneios_xhmap ready\n");
	return 0;
}

static void __exit xh_exit(void)
{
	proc_remove(xh_entry);
}

module_init(xh_init);
module_exit(xh_exit);
MODULE_LICENSE("Dual MIT/GPL");
MODULE_DESCRIPTION("OneiOS: one VMA per iOS task for xnuhost's guest RAM maps");
