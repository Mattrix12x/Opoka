/* What only C can say about a module of the Linux kernel, whose functions here are macros in part. */
#include <linux/kernel.h>
#include <linux/module.h>
#include <linux/slab.h>

MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("A module whose work is done in Opoka");

/* What `code.op` exports. */
int op_init(unsigned int n);
void op_break(unsigned int n);

/* What it asks for. */
void op_print(const u8 *text, size_t length);
void *op_alloc(size_t size);
void op_free(void *p);
void __noreturn op_trap(const u8 *text, size_t length);

static unsigned int n = 100;
static unsigned int wrong = 3;
module_param(n, uint, 0);
module_param(wrong, uint, 0);

void op_print(const u8 *text, size_t length)
{
	pr_info("opoka: %.*s\n", (int)length, text);
}

void *op_alloc(size_t size)
{
	return kmalloc(size, GFP_KERNEL);
}

void op_free(void *p)
{
	kfree(p);
}

void __noreturn op_trap(const u8 *text, size_t length)
{
	pr_err("opoka: trap: %.*s\n", (int)length, text);
	BUG();
}

static int __init start(void)
{
	int status = op_init(n);

	op_break(wrong);
	return status;
}

static void __exit stop(void)
{
	pr_info("opoka: bye\n");
}

module_init(start);
module_exit(stop);
